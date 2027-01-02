using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Autodesk.AutoCAD.Colors;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.Geometry;
using Autodesk.AutoCAD.PlottingServices;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;
using AcadColor = Autodesk.AutoCAD.Colors.Color;
using AcadPlotType = Autodesk.AutoCAD.DatabaseServices.PlotType;

namespace KtsData.AutoCadMcp.Bridge.Handlers;

public static class WriteHandlers
{
    public const string KtsOpReceiptsDictKey = "KTS_OP_RECEIPTS";
    public const string KtsOpKeyXrecord = "KTS_OP_KEY";

    private sealed class NodReceiptPayload
    {
        [System.Text.Json.Serialization.JsonPropertyName("idempotency_key")]
        public string IdempotencyKey { get; set; } = string.Empty;

        [System.Text.Json.Serialization.JsonPropertyName("execution_id")]
        public string ExecutionId { get; set; } = string.Empty;

        [System.Text.Json.Serialization.JsonPropertyName("content_hash")]
        public string? ContentHash { get; set; }

        [System.Text.Json.Serialization.JsonPropertyName("drawing_id")]
        public string DrawingId { get; set; } = string.Empty;

        [System.Text.Json.Serialization.JsonPropertyName("drawing_token_before")]
        public string DrawingTokenBefore { get; set; } = string.Empty;

        [System.Text.Json.Serialization.JsonPropertyName("created_handles")]
        public List<string> CreatedHandles { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("modified_handles")]
        public List<string> ModifiedHandles { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("deleted_handles")]
        public List<string> DeletedHandles { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("created_layers")]
        public List<string> CreatedLayers { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("modified_layers")]
        public List<string> ModifiedLayers { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("removed_layers")]
        public List<string> RemovedLayers { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("handle_mappings")]
        public List<HandleLineageMappingDto> HandleMappings { get; set; } = new();

        [System.Text.Json.Serialization.JsonPropertyName("rolled_back")]
        public bool RolledBack { get; set; }
    }

    private static string ComputeNodReceiptKey(string idempotencyKey)
    {
        var bytes = SHA256.HashData(Encoding.UTF8.GetBytes(idempotencyKey.Trim()));
        return "OP_" + Convert.ToHexString(bytes)[..32];
    }

    private static void WriteChunkedXrecord(DBDictionary dict, Transaction tr, string entryKey, string fullValue)
    {
        const int ChunkSize = 200; // safely below AutoCAD DXF 255-char string ceiling
        var tvs = new List<TypedValue>();
        if (string.IsNullOrEmpty(fullValue))
        {
            tvs.Add(new TypedValue((int)DxfCode.Text, string.Empty));
        }
        else
        {
            for (int offset = 0; offset < fullValue.Length; offset += ChunkSize)
            {
                int len = Math.Min(ChunkSize, fullValue.Length - offset);
                tvs.Add(new TypedValue((int)DxfCode.Text, fullValue.Substring(offset, len)));
            }
        }
        var rb = new ResultBuffer(tvs.ToArray());
        if (dict.Contains(entryKey))
        {
            var rec = (Xrecord)tr.GetObject(dict.GetAt(entryKey), OpenMode.ForWrite);
            rec.Data = rb;
        }
        else
        {
            var xrec = new Xrecord { Data = rb };
            dict.SetAt(entryKey, xrec);
            tr.AddNewlyCreatedDBObject(xrec, true);
        }
    }

    private static string? ReadChunkedXrecord(DBDictionary dict, Transaction tr, string entryKey)
    {
        if (!dict.Contains(entryKey)) return null;
        if (tr.GetObject(dict.GetAt(entryKey), OpenMode.ForRead, false) is not Xrecord xrec || xrec.Data is null)
            return null;
        var sb = new StringBuilder();
        foreach (TypedValue tv in xrec.Data)
        {
            if (tv.Value is string s) sb.Append(s);
        }
        return sb.Length > 0 ? sb.ToString() : null;
    }

    private static NodReceiptPayload? TryReadNodReceiptInTransaction(Database db, Transaction tr, string? idempotencyKey, string? executionId)
    {
        var nod = (DBDictionary)tr.GetObject(db.NamedObjectsDictionaryId, OpenMode.ForRead);
        if (!nod.Contains(KtsOpReceiptsDictKey)) return null;
        if (tr.GetObject(nod.GetAt(KtsOpReceiptsDictKey), OpenMode.ForRead, false) is not DBDictionary opDict)
            return null;

        if (!string.IsNullOrWhiteSpace(idempotencyKey))
        {
            var dictKey = ComputeNodReceiptKey(idempotencyKey);
            var raw = ReadChunkedXrecord(opDict, tr, dictKey);
            if (!string.IsNullOrWhiteSpace(raw))
            {
                try
                {
                    var parsed = JsonSerializer.Deserialize<NodReceiptPayload>(raw, ProtocolJson.Options);
                    if (parsed is not null && string.Equals(parsed.IdempotencyKey, idempotencyKey.Trim(), StringComparison.Ordinal))
                        return parsed;
                }
                catch { }
            }
        }

        if (!string.IsNullOrWhiteSpace(executionId))
        {
            foreach (DBDictionaryEntry entry in opDict)
            {
                var raw = ReadChunkedXrecord(opDict, tr, entry.Key);
                if (string.IsNullOrWhiteSpace(raw)) continue;
                try
                {
                    var parsed = JsonSerializer.Deserialize<NodReceiptPayload>(raw, ProtocolJson.Options);
                    if (parsed is not null && string.Equals(parsed.ExecutionId, executionId.Trim(), StringComparison.Ordinal))
                        return parsed;
                }
                catch { }
            }
        }
        return null;
    }

    private static void WriteNodReceiptInTransaction(Database db, Transaction tr, NodReceiptPayload payload)
    {
        var nod = (DBDictionary)tr.GetObject(db.NamedObjectsDictionaryId, OpenMode.ForRead);
        DBDictionary opDict;
        if (nod.Contains(KtsOpReceiptsDictKey))
        {
            opDict = (DBDictionary)tr.GetObject(nod.GetAt(KtsOpReceiptsDictKey), OpenMode.ForWrite);
        }
        else
        {
            nod.UpgradeOpen();
            opDict = new DBDictionary();
            nod.SetAt(KtsOpReceiptsDictKey, opDict);
            tr.AddNewlyCreatedDBObject(opDict, true);
        }
        var dictKey = ComputeNodReceiptKey(payload.IdempotencyKey);
        var json = JsonSerializer.Serialize(payload, ProtocolJson.Options);
        WriteChunkedXrecord(opDict, tr, dictKey, json);
    }

    private static ExecuteBatchResultDto BuildReplayFromNod(NodReceiptPayload nod, string currentToken) =>
        new()
        {
            ExecutionId = nod.ExecutionId,
            DrawingTokenBefore = nod.DrawingTokenBefore,
            DrawingTokenAfter = currentToken,
            CreatedHandles = nod.CreatedHandles,
            ModifiedHandles = nod.ModifiedHandles,
            DeletedHandles = nod.DeletedHandles,
            CreatedLayers = nod.CreatedLayers,
            ModifiedLayers = nod.ModifiedLayers,
            RemovedLayers = nod.RemovedLayers,
            HandleMappings = nod.HandleMappings,
            TransactionCommitted = !nod.RolledBack,
            RollbackAvailable = false,
            IdempotencyKey = nod.IdempotencyKey,
            ContentHash = nod.ContentHash,
            IdempotentReplay = true,
            CommittedInCadSession = !nod.RolledBack,
            PersistedToDisk = false
        };

    public static ExecutionReceiptLookupResultDto GetExecutionReceipt(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();
        var req = JsonSerializer.Deserialize<GetExecutionReceiptParamsDto>(paramsElem.GetRawText(), ProtocolJson.Options)
            ?? new GetExecutionReceiptParamsDto();

        var key = string.IsNullOrWhiteSpace(req.IdempotencyKey) ? null : req.IdempotencyKey.Trim();
        var execId = string.IsNullOrWhiteSpace(req.ExecutionId) ? null : req.ExecutionId.Trim();

        string? curDrawingId = null;
        string? curToken = null;
        var activeDoc = AcadApp.DocumentManager.MdiActiveDocument;
        if (activeDoc is not null)
        {
            router.HookDatabaseEvents(activeDoc.Database);
            curDrawingId = router.GetRevisionState(activeDoc.Database).DrawingId;
            curToken = router.GetDrawingToken(activeDoc.Database);
        }

        if (key is not null && router.IsKeyInFlight(key))
        {
            sw.Stop();
            ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
            return new ExecutionReceiptLookupResultDto
            {
                Found = false,
                InFlight = true,
                CurrentDrawingId = curDrawingId,
                CurrentDrawingToken = curToken,
                Source = "bridge_in_flight",
                Notes = $"Operation '{key}' is currently executing inside AutoCAD."
            };
        }

        BridgeExecutionReceipt? mem = null;
        if (key is not null) router.TryGetReceiptByKey(key, out mem);
        if (mem is null && execId is not null) router.TryGetReceiptByExecutionId(execId, out mem);

        if (mem is not null)
        {
            bool? hashMatched = (!string.IsNullOrWhiteSpace(req.ContentHash) && !string.IsNullOrWhiteSpace(mem.ContentHash))
                ? string.Equals(req.ContentHash.Trim(), mem.ContentHash.Trim(), StringComparison.OrdinalIgnoreCase)
                : null;
            sw.Stop();
            ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
            return new ExecutionReceiptLookupResultDto
            {
                Found = true,
                InFlight = false,
                RolledBack = mem.RolledBack,
                Source = "bridge_memory_receipt",
                CurrentDrawingId = curDrawingId,
                CurrentDrawingToken = curToken,
                CommittedInCadSession = !mem.RolledBack,
                PersistedToDisk = mem.PersistedToDisk,
                ContentHashMatched = hashMatched,
                BatchResult = mem.BatchResult,
                Notes = "Recovered from Bridge in-memory receipt cache."
            };
        }

        // Crash-between-commit-and-receipt fallback: inspect active DWG NamedObjectsDictionary (committed atomically inside tr.Commit()!)
        if (activeDoc is not null && (key is not null || execId is not null))
        {
            var db = activeDoc.Database;
            using (activeDoc.LockDocument())
            using (var tr = db.TransactionManager.StartTransaction())
            {
                var nodRec = TryReadNodReceiptInTransaction(db, tr, key, execId);
                tr.Commit();
                if (nodRec is not null)
                {
                    bool? hashMatched = (!string.IsNullOrWhiteSpace(req.ContentHash) && !string.IsNullOrWhiteSpace(nodRec.ContentHash))
                        ? string.Equals(req.ContentHash.Trim(), nodRec.ContentHash.Trim(), StringComparison.OrdinalIgnoreCase)
                        : null;
                    var batchDto = BuildReplayFromNod(nodRec, curToken ?? string.Empty);
                    sw.Stop();
                    ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
                    return new ExecutionReceiptLookupResultDto
                    {
                        Found = true,
                        InFlight = false,
                        RolledBack = nodRec.RolledBack,
                        Source = "dwg_nod_xrecord_recovery",
                        CurrentDrawingId = curDrawingId,
                        CurrentDrawingToken = curToken,
                        CommittedInCadSession = !nodRec.RolledBack,
                        PersistedToDisk = false,
                        ContentHashMatched = hashMatched,
                        BatchResult = batchDto,
                        Notes = "Recovered directly from atomic in-DWG NamedObjectsDictionary KTS_OP_RECEIPTS."
                    };
                }
            }
        }

        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
        return new ExecutionReceiptLookupResultDto
        {
            Found = false,
            InFlight = false,
            RolledBack = false,
            CurrentDrawingId = curDrawingId,
            CurrentDrawingToken = curToken,
            CommittedInCadSession = false,
            PersistedToDisk = false,
            Notes = "No receipt found in Bridge memory or active DWG NamedObjectsDictionary."
        };
    }

    public static ExecuteBatchResultDto ExecuteBatch(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();

        if (router.IsReadOnly)
        {
            throw new BridgeException("PERMISSION_DENIED", "AutoCAD Bridge is in read_only mode. Run MCPREADWRITE to allow edits.");
        }

        var batch = JsonSerializer.Deserialize<ExecuteBatchParamsDto>(paramsElem.GetRawText(), ProtocolJson.Options)
            ?? throw new BridgeException("INVALID_PARAMETERS", "Malformed execute_batch payload.");

        var doc = router.RequireActiveDocument();
        if (doc.IsReadOnly)
        {
            throw new BridgeException("PERMISSION_DENIED", $"Drawing '{doc.Name}' is opened read-only.");
        }

        var db = doc.Database;
        var currentDrawingId = router.GetRevisionState(db).DrawingId;
        var currentToken = router.GetDrawingToken(db);
        var idempotencyKey = string.IsNullOrWhiteSpace(batch.IdempotencyKey) ? null : batch.IdempotencyKey.Trim();
        var contentHash = string.IsNullOrWhiteSpace(batch.ContentHash) ? null : batch.ContentHash.Trim();

        // P0.4: Check existing Bridge receipt & in-DWG atomic NOD receipt BEFORE drawing_token rejection!
        if (idempotencyKey is not null)
        {
            if (router.TryGetReceiptByKey(idempotencyKey, out var existingMem) && existingMem is not null)
            {
                if (!string.Equals(existingMem.DrawingId, currentDrawingId, StringComparison.OrdinalIgnoreCase))
                {
                    throw new BridgeException(
                        "IDEMPOTENCY_CONFLICT",
                        $"Idempotency key '{idempotencyKey}' belongs to drawing '{existingMem.DrawingId}', not active drawing '{currentDrawingId}'.");
                }
                if (contentHash is not null && existingMem.ContentHash is not null &&
                    !string.Equals(contentHash, existingMem.ContentHash, StringComparison.OrdinalIgnoreCase))
                {
                    throw new BridgeException(
                        "IDEMPOTENCY_CONFLICT",
                        $"Idempotency key '{idempotencyKey}' was already used with different operation content.");
                }
                if (existingMem.RolledBack)
                {
                    throw new BridgeException(
                        "IDEMPOTENCY_CONFLICT",
                        $"Idempotency key '{idempotencyKey}' was already executed and rolled back.");
                }
                sw.Stop();
                ctx.Timings.AutocadExecuteMs = sw.Elapsed.TotalMilliseconds;
                return new ExecuteBatchResultDto
                {
                    ExecutionId = existingMem.BatchResult.ExecutionId,
                    DrawingTokenBefore = existingMem.BatchResult.DrawingTokenBefore,
                    DrawingTokenAfter = existingMem.BatchResult.DrawingTokenAfter,
                    CreatedHandles = existingMem.BatchResult.CreatedHandles,
                    ModifiedHandles = existingMem.BatchResult.ModifiedHandles,
                    DeletedHandles = existingMem.BatchResult.DeletedHandles,
                    CreatedLayers = existingMem.BatchResult.CreatedLayers,
                    ModifiedLayers = existingMem.BatchResult.ModifiedLayers,
                    RemovedLayers = existingMem.BatchResult.RemovedLayers,
                    HandleMappings = existingMem.BatchResult.HandleMappings,
                    TransactionCommitted = existingMem.BatchResult.TransactionCommitted,
                    RollbackAvailable = existingMem.BatchResult.RollbackAvailable,
                    IdempotencyKey = idempotencyKey,
                    ContentHash = existingMem.ContentHash,
                    IdempotentReplay = true,
                    CommittedInCadSession = true,
                    PersistedToDisk = existingMem.PersistedToDisk
                };
            }

            // Fallback check against in-DWG NOD (covers Bridge reload or crash-between-commit-and-receipt!)
            using (doc.LockDocument())
            using (var checkTr = db.TransactionManager.StartTransaction())
            {
                var nodRec = TryReadNodReceiptInTransaction(db, checkTr, idempotencyKey, null);
                checkTr.Commit();
                if (nodRec is not null)
                {
                    if (contentHash is not null && nodRec.ContentHash is not null &&
                        !string.Equals(contentHash, nodRec.ContentHash, StringComparison.OrdinalIgnoreCase))
                    {
                        throw new BridgeException(
                            "IDEMPOTENCY_CONFLICT",
                            $"In-DWG receipt for key '{idempotencyKey}' has different content_hash.");
                    }
                    if (nodRec.RolledBack)
                    {
                        throw new BridgeException(
                            "IDEMPOTENCY_CONFLICT",
                            $"In-DWG receipt for key '{idempotencyKey}' was already rolled back.");
                    }
                    sw.Stop();
                    ctx.Timings.AutocadExecuteMs = sw.Elapsed.TotalMilliseconds;
                    return BuildReplayFromNod(nodRec, currentToken);
                }
            }
        }

        if (!string.Equals(currentToken, batch.DrawingToken, StringComparison.Ordinal))
        {
            throw new BridgeException(
                "DRAWING_TOKEN_MISMATCH",
                $"Active drawing changed (expected '{batch.DrawingToken}', current '{currentToken}'). Re-inspect drawing_info.");
        }

        var createdHandles = new List<string>();
        var modifiedHandles = new List<string>();
        var deletedHandles = new List<string>();
        var createdLayers = new List<string>();
        var modifiedLayers = new List<string>();
        var removedLayers = new List<string>();
        var createdBlocks = new List<string>();
        var modifiedBlocks = new List<string>();
        var batchWarnings = new List<string>();
        var createdBlockJournal = new List<(ObjectId BlockId, string Name)>();
        var modifiedBlockSnapshots = new List<BlockDefinitionSnapshot>();
        var handleMappings = new List<HandleLineageMappingDto>();
        var modifiedLayerSnapshots = new List<LayerSnapshot>();
        var removedLayerSnapshots = new List<LayerSnapshot>();
        var mergedEntityLayerSnapshots = new List<(ObjectId EntityId, string OldLayer)>();
        var modifiedSnapshots = new List<EntitySnapshot>();
        var postFingerprints = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

        router.EnterInFlightKey(idempotencyKey);
        try
        {
            using (doc.LockDocument())
            using (var tr = db.TransactionManager.StartTransaction())
            {
                // Preserve native AutoCAD UNDO recording so operator can always Ctrl+Z
                if (!db.UndoRecording)
                {
                    db.DisableUndoRecording(false);
                }

                var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
                var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForWrite);

                foreach (var opElem in batch.Operations)
                {
                    ctx.ThrowIfCancelledOrExpired();
                    if (!opElem.TryGetProperty("op", out var opProp) || opProp.GetString() is not { } opName)
                    {
                        throw new BridgeException("INVALID_PARAMETERS", "Operation missing 'op' discriminator.");
                    }

                    switch (opName)
                    {
                        case "create_lines":
                            HandleCreateLines(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_polylines":
                            HandleCreatePolylines(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_circles":
                            HandleCreateCircles(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_arcs":
                            HandleCreateArcs(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_splines":
                            HandleCreateSplines(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_texts":
                            HandleCreateTexts(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_mtexts":
                        case "create_m_texts":
                            HandleCreateMTexts(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_mleaders":
                        case "create_m_leaders":
                            HandleCreateMLeaders(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_hatches":
                            HandleCreateHatches(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_dimensions":
                            HandleCreateDimensions(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_tables":
                            HandleCreateTables(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "insert_blocks":
                            HandleInsertBlocks(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                            break;
                        case "create_block_definition":
                            HandleCreateBlockDefinition(
                                db, tr, bt, ms, opElem,
                                createdHandles, deletedHandles, createdBlocks, createdBlockJournal,
                                handleMappings, postFingerprints, ctx);
                            break;
                        case "edit_block_definition":
                            HandleEditBlockDefinition(
                                db, tr, bt, ms, opElem,
                                modifiedHandles, modifiedBlocks, modifiedBlockSnapshots,
                                batchWarnings, postFingerprints, ctx);
                            break;
                        case "import_block_from_dwg":
                            HandleImportBlockFromDwg(
                                db, tr, bt, opElem,
                                createdBlocks, createdBlockJournal, batchWarnings, ctx);
                            break;
                        case "manage_layers":
                            HandleManageLayers(
                                db, tr, opElem,
                                createdLayers, modifiedLayers, removedLayers,
                                modifiedLayerSnapshots, removedLayerSnapshots, mergedEntityLayerSnapshots, ctx);
                            break;
                        case "copy_entities":
                            HandleCopyEntities(db, tr, ms, opElem, createdHandles, handleMappings, postFingerprints, ctx);
                            break;
                        case "mirror_entities":
                            HandleMirrorEntities(db, tr, ms, opElem, createdHandles, deletedHandles, handleMappings, postFingerprints, ctx);
                            break;
                        case "array_entities":
                            HandleArrayEntities(db, tr, ms, opElem, createdHandles, handleMappings, postFingerprints, ctx);
                            break;
                        case "modify_entities":
                            HandleModifyEntities(db, tr, opElem, modifiedHandles, modifiedSnapshots, postFingerprints, ctx);
                            break;
                        case "delete_entities":
                            HandleDeleteEntities(db, tr, opElem, deletedHandles, postFingerprints, ctx);
                            break;
                        default:
                            throw new BridgeException("INVALID_PARAMETERS", $"Unsupported CAD operation '{opName}'.");
                    }
                }

                // Atomic P0.4 in-DWG receipt & entity Xrecord stamp committed inside the SAME Transaction!
                if (idempotencyKey is not null)
                {
                    var stampVal = $"{idempotencyKey}|{batch.ExecutionId}";
                    if (stampVal.Length > 240) stampVal = stampVal[..240];
                    foreach (var ch in createdHandles)
                    {
                        if (ReadHandlers.TryParseHandle(ch, out var hv) && db.TryGetObjectId(hv, out var oid) && !oid.IsNull && !oid.IsErased)
                        {
                            if (tr.GetObject(oid, OpenMode.ForWrite, false) is Entity createdEnt)
                            {
                                WriteXrecordString(createdEnt, tr, KtsOpKeyXrecord, stampVal);
                            }
                        }
                    }

                    WriteNodReceiptInTransaction(db, tr, new NodReceiptPayload
                    {
                        IdempotencyKey = idempotencyKey,
                        ExecutionId = batch.ExecutionId,
                        ContentHash = contentHash,
                        DrawingId = currentDrawingId,
                        DrawingTokenBefore = currentToken,
                        CreatedHandles = createdHandles,
                        ModifiedHandles = modifiedHandles,
                        DeletedHandles = deletedHandles,
                        CreatedLayers = createdLayers,
                        ModifiedLayers = modifiedLayers,
                        RemovedLayers = removedLayers,
                        HandleMappings = handleMappings,
                        RolledBack = false
                    });
                }

                // Final atomic gate right before committing to DWG: prevents late commit after timeout/cancel!
                ctx.ThrowIfCancelledOrExpired();
                tr.Commit();
            }

            doc.Editor.Regen();
            var tokenAfter = router.BumpDrawingRevision(db);
            sw.Stop();
            ctx.Timings.AutocadExecuteMs = sw.Elapsed.TotalMilliseconds;

            router.StoreJournal(new ExecutionJournal
            {
                ExecutionId = batch.ExecutionId,
                IdempotencyKey = idempotencyKey,
                DrawingId = currentDrawingId,
                CreatedHandles = createdHandles,
                ModifiedSnapshots = modifiedSnapshots,
                DeletedHandles = deletedHandles,
                CreatedLayers = createdLayers,
                ModifiedLayerSnapshots = modifiedLayerSnapshots,
                RemovedLayerSnapshots = removedLayerSnapshots,
                MergedEntityLayerSnapshots = mergedEntityLayerSnapshots,
                CreatedBlocks = createdBlockJournal,
                ModifiedBlockSnapshots = modifiedBlockSnapshots,
                PostExecutionFingerprints = postFingerprints
            });

            var resultDto = new ExecuteBatchResultDto
            {
                ExecutionId = batch.ExecutionId,
                DrawingTokenBefore = currentToken,
                DrawingTokenAfter = tokenAfter,
                CreatedHandles = createdHandles,
                ModifiedHandles = modifiedHandles,
                DeletedHandles = deletedHandles,
                CreatedLayers = createdLayers,
                ModifiedLayers = modifiedLayers,
                RemovedLayers = removedLayers,
                CreatedBlocks = createdBlocks,
                ModifiedBlocks = modifiedBlocks,
                HandleMappings = handleMappings,
                Warnings = batchWarnings,
                TransactionCommitted = true,
                RollbackAvailable = true,
                IdempotencyKey = idempotencyKey,
                ContentHash = contentHash,
                IdempotentReplay = false,
                CommittedInCadSession = true,
                PersistedToDisk = false
            };

            if (idempotencyKey is not null)
            {
                // Strictly env-gated test hook simulating crash between tr.Commit() and Bridge memory receipt storage
                var skipMemMarker = Environment.GetEnvironmentVariable("AUTOCAD_MCP_TEST_SKIP_MEMORY_RECEIPT_ONCE");
                bool skipMem = false;
                if (!string.IsNullOrWhiteSpace(skipMemMarker) && File.Exists(skipMemMarker))
                {
                    try { File.Delete(skipMemMarker); } catch { }
                    skipMem = true;
                }
                if (!skipMem)
                {
                    router.StoreReceipt(new BridgeExecutionReceipt
                    {
                        IdempotencyKey = idempotencyKey,
                        ExecutionId = batch.ExecutionId,
                        ContentHash = contentHash,
                        DrawingId = currentDrawingId,
                        RolledBack = false,
                        PersistedToDisk = false,
                        BatchResult = resultDto
                    });
                }
            }

            return resultDto;
        }
        finally
        {
            router.ExitInFlightKey(idempotencyKey);
        }
    }

    public static RollbackResultDto RollbackExecution(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();

        if (router.IsReadOnly)
        {
            throw new BridgeException("PERMISSION_DENIED", "AutoCAD Bridge is in read_only mode.");
        }

        var req = JsonSerializer.Deserialize<RollbackParamsDto>(paramsElem.GetRawText(), ProtocolJson.Options)
            ?? throw new BridgeException("INVALID_PARAMETERS", "Malformed rollback_execution payload.");

        if (!router.TryGetJournal(req.ExecutionId, out var journal) || journal is null)
        {
            throw new BridgeException(
                "EXECUTION_NOT_FOUND",
                $"No rollback journal exists for execution '{req.ExecutionId}'.");
        }

        var doc = router.FindDocumentByDrawingId(journal.DrawingId)
            ?? throw new BridgeException("DRAWING_NOT_FOUND", "Target drawing for rollback is no longer open.");

        var db = doc.Database;
        var erasedCreated = new List<string>();
        var restoredModified = new List<string>();
        var restoredDeleted = new List<string>();
        var restoredLayers = new List<string>();
        var removedCreatedLayers = new List<string>();
        var restoredBlocks = new List<string>();
        var removedCreatedBlocks = new List<string>();
        var conflicts = new List<string>();

        using (doc.LockDocument())
        using (var tr = db.TransactionManager.StartTransaction())
        {
            // Phase 1: Conflict detection against post-execution fingerprints BEFORE mutating anything
            foreach (var kv in journal.PostExecutionFingerprints)
            {
                ctx.ThrowIfCancelledOrExpired();
                var h = kv.Key;
                var expectedFp = kv.Value;

                if (!ReadHandlers.TryParseHandle(h, out var hv) || !db.TryGetObjectId(hv, out var id) || id.IsNull)
                {
                    conflicts.Add($"{h}: handle no longer resolvable in database");
                    continue;
                }

                var obj = tr.GetObject(id, OpenMode.ForRead, openErased: true);
                if (obj is not Entity ent)
                {
                    conflicts.Add($"{h}: object is no longer an Entity");
                    continue;
                }

                var actualFp = ent.IsErased ? "ERASED" : ComputeEntityFingerprint(ent, tr);
                if (!string.Equals(actualFp, expectedFp, StringComparison.Ordinal))
                {
                    conflicts.Add($"{h}: state changed externally after execution (expected={expectedFp}, actual={actualFp})");
                }
            }

            // Phase 1a (non-overridable): Before mutating anything, verify no created block definition
            // still has external BlockReferences (in ModelSpace, any PaperSpace layout, or nested inside
            // any other block definition) outside the handles/blocks created by this exact execution.
            // Even force=true MUST NOT erase a block definition that is still referenced!
            if (journal.CreatedBlocks.Count > 0)
            {
                var createdHandleSet = new HashSet<string>(journal.CreatedHandles, StringComparer.OrdinalIgnoreCase);
                var createdBlockIdSet = new HashSet<ObjectId>(journal.CreatedBlocks.Select(x => x.BlockId));
                var btCheck = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
                var msIdCheck = btCheck[BlockTableRecord.ModelSpace];
                var blockRefConflicts = new List<string>();

                foreach (var (bid, bname) in journal.CreatedBlocks)
                {
                    ctx.ThrowIfCancelledOrExpired();
                    if (bid.IsNull || bid.IsErased) continue;
                    var extRefs = new List<string>();

                    foreach (ObjectId ownerBtrId in btCheck)
                    {
                        ctx.ThrowIfCancelledOrExpired();
                        if (ownerBtrId.IsNull || ownerBtrId.IsErased || createdBlockIdSet.Contains(ownerBtrId))
                            continue;
                        if (tr.GetObject(ownerBtrId, OpenMode.ForRead, false) is not BlockTableRecord ownerBtr || ownerBtr.IsErased)
                            continue;

                        string? ownerLabel = null;
                        foreach (ObjectId eid in ownerBtr)
                        {
                            if (eid.IsNull || eid.IsErased) continue;
                            if (tr.GetObject(eid, OpenMode.ForRead, false) is BlockReference br && !(br is Table) && !br.IsErased)
                            {
                                bool targetsCreatedBlock =
                                    br.BlockTableRecord == bid ||
                                    (br.DynamicBlockTableRecord.IsValid && br.DynamicBlockTableRecord == bid);
                                if (!targetsCreatedBlock) continue;

                                var brH = br.Handle.ToString();
                                if (createdHandleSet.Contains(brH)) continue;

                                if (ownerLabel is null)
                                {
                                    if (ownerBtrId == msIdCheck)
                                        ownerLabel = "ModelSpace";
                                    else if (ownerBtr.IsLayout)
                                    {
                                        string layName = ownerBtr.Name;
                                        if (!ownerBtr.LayoutId.IsNull && !ownerBtr.LayoutId.IsErased &&
                                            tr.GetObject(ownerBtr.LayoutId, OpenMode.ForRead, false) is Layout lay &&
                                            !string.IsNullOrWhiteSpace(lay.LayoutName))
                                        {
                                            layName = lay.LayoutName;
                                        }
                                        ownerLabel = $"Layout '{layName}'";
                                    }
                                    else
                                    {
                                        ownerLabel = $"nested block '{ownerBtr.Name}'";
                                    }
                                }
                                extRefs.Add($"{brH} (in {ownerLabel})");
                            }
                        }
                    }

                    if (extRefs.Count > 0)
                    {
                        blockRefConflicts.Add(
                            $"block '{bname}' still has {extRefs.Count} external reference(s): {string.Join(", ", extRefs.Take(10))}");
                    }
                }

                if (blockRefConflicts.Count > 0)
                {
                    // Abort transaction cleanly without modifying anything and keep journal intact.
                    // Never overridable even with force=true.
                    throw new BridgeException(
                        "ROLLBACK_CONFLICT",
                        $"Rollback refused without modifying the drawing because created block definition(s) still have external references (cannot be overridden with force=true): {string.Join("; ", blockRefConflicts)}.");
                }
            }

            if (conflicts.Count > 0 && !req.Force)
            {
                // Abort transaction cleanly and keep journal intact so caller can inspect or retry with force=true
                throw new BridgeException(
                    "ROLLBACK_CONFLICT",
                    $"Rollback aborted due to {conflicts.Count} conflict(s): {string.Join("; ", conflicts)}. Pass force=true to override.");
            }

            // Phase 2: Perform atomic rollback
            foreach (var h in journal.CreatedHandles)
            {
                ctx.ThrowIfCancelledOrExpired();
                if (ReadHandlers.TryParseHandle(h, out var hv) && db.TryGetObjectId(hv, out var id) && !id.IsErased)
                {
                    if (tr.GetObject(id, OpenMode.ForWrite, false) is Entity ent)
                    {
                        ent.Erase(true);
                        erasedCreated.Add(h);
                    }
                }
            }

            for (int i = journal.ModifiedSnapshots.Count - 1; i >= 0; i--)
            {
                ctx.ThrowIfCancelledOrExpired();
                var snap = journal.ModifiedSnapshots[i];
                if (ReadHandlers.TryParseHandle(snap.Handle, out var hv) && db.TryGetObjectId(hv, out var id))
                {
                    if (tr.GetObject(id, OpenMode.ForWrite, openErased: true) is Entity ent)
                    {
                        if (ent.IsErased) ent.Erase(false);
                        RestoreEntitySnapshot(ent, snap, tr);
                        restoredModified.Add(snap.Handle);
                    }
                }
            }

            foreach (var h in journal.DeletedHandles)
            {
                ctx.ThrowIfCancelledOrExpired();
                if (ReadHandlers.TryParseHandle(h, out var hv) && db.TryGetObjectId(hv, out var id))
                {
                    if (tr.GetObject(id, OpenMode.ForWrite, openErased: true) is Entity ent && ent.IsErased)
                    {
                        ent.Erase(false);
                        restoredDeleted.Add(h);
                    }
                }
            }

            // Restore removed (merged/purged), modified, and created layers
            if (journal.RemovedLayerSnapshots.Count > 0 ||
                journal.MergedEntityLayerSnapshots.Count > 0 ||
                journal.ModifiedLayerSnapshots.Count > 0 ||
                journal.CreatedLayers.Count > 0)
            {
                var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
                for (int i = journal.RemovedLayerSnapshots.Count - 1; i >= 0; i--)
                {
                    var rs = journal.RemovedLayerSnapshots[i];
                    if (!rs.LayerId.IsNull &&
                        tr.GetObject(rs.LayerId, OpenMode.ForWrite, openErased: true) is LayerTableRecord rltr)
                    {
                        if (rltr.IsErased) rltr.Erase(false);
                        rltr.Color = AcadColor.FromColorIndex(ColorMethod.ByAci, rs.ColorIndex);
                        if (!rs.LinetypeObjectId.IsNull && !rs.LinetypeObjectId.IsErased)
                            rltr.LinetypeObjectId = rs.LinetypeObjectId;
                        rltr.LineWeight = rs.LineWeight;
                        rltr.IsOff = rs.IsOff;
                        if (rltr.ObjectId != db.Clayer) rltr.IsFrozen = rs.IsFrozen;
                        rltr.IsLocked = rs.IsLocked;
                        rltr.IsPlottable = rs.IsPlottable;
                        restoredLayers.Add(rs.Name);
                    }
                }
                for (int i = journal.MergedEntityLayerSnapshots.Count - 1; i >= 0; i--)
                {
                    var (eid, oldLayer) = journal.MergedEntityLayerSnapshots[i];
                    if (!eid.IsNull && !eid.IsErased &&
                        tr.GetObject(eid, OpenMode.ForWrite, false) is Entity ment && !ment.IsErased)
                    {
                        ment.Layer = oldLayer;
                    }
                }
                for (int i = journal.ModifiedLayerSnapshots.Count - 1; i >= 0; i--)
                {
                    var ls = journal.ModifiedLayerSnapshots[i];
                    LayerTableRecord? ltr = null;
                    if (!ls.LayerId.IsNull && !ls.LayerId.IsErased)
                    {
                        ltr = tr.GetObject(ls.LayerId, OpenMode.ForWrite) as LayerTableRecord;
                    }
                    else
                    {
                        var lookupName = ls.RenamedTo ?? ls.Name;
                        if (lt.Has(lookupName))
                            ltr = (LayerTableRecord)tr.GetObject(lt[lookupName], OpenMode.ForWrite);
                    }
                    if (ltr is not null)
                    {
                        if (!string.IsNullOrWhiteSpace(ls.RenamedTo) &&
                            !string.Equals(ltr.Name, ls.Name, StringComparison.Ordinal))
                        {
                            ltr.Name = ls.Name;
                        }
                        ltr.Color = AcadColor.FromColorIndex(ColorMethod.ByAci, ls.ColorIndex);
                        if (!ls.LinetypeObjectId.IsNull && !ls.LinetypeObjectId.IsErased)
                            ltr.LinetypeObjectId = ls.LinetypeObjectId;
                        ltr.LineWeight = ls.LineWeight;
                        ltr.IsOff = ls.IsOff;
                        if (ltr.ObjectId != db.Clayer) ltr.IsFrozen = ls.IsFrozen;
                        ltr.IsLocked = ls.IsLocked;
                        ltr.IsPlottable = ls.IsPlottable;
                        restoredLayers.Add(ls.Name);
                    }
                }
                foreach (var createdLayer in journal.CreatedLayers)
                {
                    if (lt.Has(createdLayer) && lt[createdLayer] != db.Clayer)
                    {
                        try
                        {
                            var ltr = (LayerTableRecord)tr.GetObject(lt[createdLayer], OpenMode.ForWrite);
                            ltr.Erase(true);
                            removedCreatedLayers.Add(createdLayer);
                        }
                        catch { /* Layer referenced elsewhere; leave intact */ }
                    }
                }
            }

            // Restore modified block definitions and every affected BlockReference (in reverse order)
            for (int i = journal.ModifiedBlockSnapshots.Count - 1; i >= 0; i--)
            {
                ctx.ThrowIfCancelledOrExpired();
                var bsnap = journal.ModifiedBlockSnapshots[i];
                if (bsnap.BlockTableRecordId.IsNull) continue;
                if (tr.GetObject(bsnap.BlockTableRecordId, OpenMode.ForWrite, openErased: true) is not BlockTableRecord btr) continue;
                if (btr.IsErased) btr.Erase(false);

                foreach (var rsnap in bsnap.ModifiedReferences)
                {
                    ctx.ThrowIfCancelledOrExpired();
                    if (rsnap.BlockRefId.IsNull) continue;
                    if (tr.GetObject(rsnap.BlockRefId, OpenMode.ForRead, openErased: true) is not BlockReference br || br.IsErased)
                        continue;

                    foreach (var addedAttId in rsnap.AddedAttributeRefIds)
                    {
                        if (!addedAttId.IsNull && !addedAttId.IsErased &&
                            tr.GetObject(addedAttId, OpenMode.ForWrite, false) is AttributeReference addedAtt)
                        {
                            addedAtt.Erase(true);
                        }
                    }

                    foreach (var (origAttId, _, origText) in rsnap.OriginalAttributes)
                    {
                        if (!origAttId.IsNull &&
                            tr.GetObject(origAttId, OpenMode.ForWrite, openErased: true) is AttributeReference origAtt)
                        {
                            if (origAtt.IsErased) origAtt.Erase(false);
                            if (origAtt.TextString != origText) origAtt.TextString = origText;
                        }
                    }

                    try
                    {
                        br.UpgradeOpen();
                        br.RecordGraphicsModified(true);
                    }
                    catch { /* Locked-layer reference still reflects restored BTR on Regen */ }

                    if (!restoredModified.Contains(rsnap.Handle, StringComparer.OrdinalIgnoreCase))
                        restoredModified.Add(rsnap.Handle);
                }

                foreach (var addedId in bsnap.AddedNewMemberIds)
                {
                    if (!addedId.IsNull && !addedId.IsErased &&
                        tr.GetObject(addedId, OpenMode.ForWrite, false) is DBObject addedObj)
                    {
                        addedObj.Erase(true);
                    }
                }

                foreach (var oldId in bsnap.ErasedOldMemberIds)
                {
                    if (!oldId.IsNull &&
                        tr.GetObject(oldId, OpenMode.ForWrite, openErased: true) is DBObject oldObj &&
                        oldObj.IsErased)
                    {
                        oldObj.Erase(false);
                    }
                }

                if (!string.Equals(btr.Name, bsnap.OldName, StringComparison.Ordinal))
                    btr.Name = bsnap.OldName;
                btr.Comments = bsnap.OldDescription;
                restoredBlocks.Add(bsnap.OldName);
            }

            // Erase newly created block definitions (after any replacement BlockReference was erased above)
            for (int i = journal.CreatedBlocks.Count - 1; i >= 0; i--)
            {
                ctx.ThrowIfCancelledOrExpired();
                var (bid, bname) = journal.CreatedBlocks[i];
                if (!bid.IsNull && !bid.IsErased &&
                    tr.GetObject(bid, OpenMode.ForWrite, false) is BlockTableRecord btr)
                {
                    btr.Erase(true);
                    removedCreatedBlocks.Add(bname);
                }
            }

            if (!string.IsNullOrWhiteSpace(journal.IdempotencyKey))
            {
                var existingNod = TryReadNodReceiptInTransaction(db, tr, journal.IdempotencyKey, req.ExecutionId);
                if (existingNod is not null)
                {
                    existingNod.RolledBack = true;
                    WriteNodReceiptInTransaction(db, tr, existingNod);
                }
            }

            ctx.ThrowIfCancelledOrExpired();
            tr.Commit();
        }

        // Consume journal only after successful commit
        router.RemoveJournal(req.ExecutionId);
        router.MarkReceiptRolledBack(req.ExecutionId);
        doc.Editor.Regen();
        var tokenAfter = router.BumpDrawingRevision(db);
        sw.Stop();
        ctx.Timings.AutocadExecuteMs = sw.Elapsed.TotalMilliseconds;

        return new RollbackResultDto
        {
            ExecutionId = req.ExecutionId,
            RolledBack = true,
            ErasedCreatedHandles = erasedCreated,
            RestoredModifiedHandles = restoredModified,
            RestoredDeletedHandles = restoredDeleted,
            RestoredLayers = restoredLayers,
            RemovedCreatedLayers = removedCreatedLayers,
            RestoredBlocks = restoredBlocks,
            RemovedCreatedBlocks = removedCreatedBlocks,
            ConflictsOverridden = conflicts,
            DrawingTokenAfter = tokenAfter,
            Verified = true
        };
    }

    internal static string ComputeEntityFingerprint(Entity ent, Transaction? tr = null)
    {
        var ci = CultureInfo.InvariantCulture;
        var sb = new StringBuilder(128);
        sb.Append(ent.GetType().Name).Append('|')
          .Append(ent.Layer).Append('|')
          .Append(ent.ColorIndex.ToString(ci));

        switch (ent)
        {
            case Line l:
                sb.Append('|')
                  .Append(l.StartPoint.X.ToString("R", ci)).Append(',')
                  .Append(l.StartPoint.Y.ToString("R", ci)).Append(',')
                  .Append(l.StartPoint.Z.ToString("R", ci)).Append("->")
                  .Append(l.EndPoint.X.ToString("R", ci)).Append(',')
                  .Append(l.EndPoint.Y.ToString("R", ci)).Append(',')
                  .Append(l.EndPoint.Z.ToString("R", ci));
                break;
            case Circle c:
                sb.Append('|')
                  .Append(c.Center.X.ToString("R", ci)).Append(',')
                  .Append(c.Center.Y.ToString("R", ci)).Append(',')
                  .Append(c.Center.Z.ToString("R", ci)).Append(":r=")
                  .Append(c.Radius.ToString("R", ci));
                break;
            case Arc a:
                sb.Append('|')
                  .Append(a.Center.X.ToString("R", ci)).Append(',')
                  .Append(a.Center.Y.ToString("R", ci)).Append(":r=")
                  .Append(a.Radius.ToString("R", ci)).Append(":a=")
                  .Append(a.StartAngle.ToString("R", ci)).Append("..")
                  .Append(a.EndAngle.ToString("R", ci));
                break;
            case Spline sp:
                sb.Append("|deg=").Append(sp.Degree.ToString(ci))
                  .Append("|nf=").Append(sp.NumFitPoints.ToString(ci))
                  .Append("|nc=").Append(sp.NumControlPoints.ToString(ci));
                break;
            case Polyline pl:
                sb.Append("|n=").Append(pl.NumberOfVertices.ToString(ci))
                  .Append("|cl=").Append(pl.Closed ? "1" : "0")
                  .Append("|el=").Append(pl.Elevation.ToString("R", ci))
                  .Append("|nm=").Append(pl.Normal.X.ToString("R", ci)).Append(',')
                  .Append(pl.Normal.Y.ToString("R", ci)).Append(',')
                  .Append(pl.Normal.Z.ToString("R", ci));
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var pt = pl.GetPoint3dAt(i);
                    sb.Append(';').Append(pt.X.ToString("R", ci)).Append(',')
                      .Append(pt.Y.ToString("R", ci)).Append(',')
                      .Append(pt.Z.ToString("R", ci)).Append(',')
                      .Append(pl.GetBulgeAt(i).ToString("R", ci));
                }
                break;
            case DBText dbt:
                var dbtAnchor = (dbt.HorizontalMode != TextHorizontalMode.TextLeft || dbt.VerticalMode != TextVerticalMode.TextBase)
                    ? dbt.AlignmentPoint
                    : dbt.Position;
                sb.Append("|txt=").Append(dbt.TextString)
                  .Append("|h=").Append(dbt.Height.ToString("R", ci))
                  .Append("|p=").Append(dbtAnchor.X.ToString("R", ci)).Append(',').Append(dbtAnchor.Y.ToString("R", ci));
                break;
            case MText mt:
                sb.Append("|mtxt=").Append(mt.Contents)
                  .Append("|h=").Append(mt.TextHeight.ToString("R", ci))
                  .Append("|p=").Append(mt.Location.X.ToString("R", ci)).Append(',').Append(mt.Location.Y.ToString("R", ci));
                break;
            case MLeader mld:
                sb.Append("|mld=").Append(mld.ContentType == ContentType.MTextContent ? (mld.MText?.Text ?? "") : "")
                  .Append("|lc=").Append(mld.LeaderCount.ToString(ci));
                break;
            case Hatch h:
                sb.Append("|pat=").Append(h.PatternName)
                  .Append("|sc=").Append(h.PatternScale.ToString("R", ci))
                  .Append("|lp=").Append(h.NumberOfLoops.ToString(ci));
                break;
            case Dimension dim:
                sb.Append("|dim=").Append(dim.DimensionText)
                  .Append("|m=").Append(dim.Measurement.ToString("R", ci));
                break;
            case Table tb:
                sb.Append("|tbl=").Append(tb.Rows.Count.ToString(ci)).Append('x').Append(tb.Columns.Count.ToString(ci))
                  .Append("|p=").Append(tb.Position.X.ToString("R", ci)).Append(',').Append(tb.Position.Y.ToString("R", ci)).Append(',').Append(tb.Position.Z.ToString("R", ci))
                  .Append("|st=").Append(tb.TableStyle.ToString());
                break;
            case BlockReference br:
                sb.Append("|blk=").Append(br.Name)
                  .Append("|p=").Append(br.Position.X.ToString("R", ci)).Append(',').Append(br.Position.Y.ToString("R", ci))
                  .Append("|r=").Append(br.Rotation.ToString("R", ci));
                if (tr is not null && br.AttributeCollection.Count > 0)
                {
                    foreach (ObjectId attId in br.AttributeCollection)
                    {
                        if (!attId.IsNull && !attId.IsErased &&
                            tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference attRef)
                        {
                            sb.Append("|a:").Append(attRef.Tag).Append('=').Append(attRef.TextString ?? string.Empty);
                        }
                    }
                }
                break;
        }
        return sb.ToString();
    }

    private static void HandleCreateLines(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("lines", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_lines missing 'lines' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var start = ReadPoint(item, "start");
            var end = ReadPoint(item, "end");
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            var line = new Line(start, end);
            if (layer is not null) line.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) line.ColorIndex = aci;

            ms.AppendEntity(line);
            tr.AddNewlyCreatedDBObject(line, true);
            var h = line.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(line);
        }
    }

    private static void HandleCreatePolylines(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("polylines", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_polylines missing 'polylines' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            if (!item.TryGetProperty("vertices", out var verts) || verts.ValueKind != JsonValueKind.Array)
                throw new BridgeException("INVALID_PARAMETERS", "Polyline missing 'vertices' array.");

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            var pl = new Polyline();
            int idx = 0;
            foreach (var v in verts.EnumerateArray())
            {
                double x = v.GetProperty("x").GetDouble();
                double y = v.GetProperty("y").GetDouble();
                double bulge = v.TryGetProperty("bulge", out var bProp) ? bProp.GetDouble() : 0.0;
                double sw = v.TryGetProperty("start_width", out var swProp) && swProp.ValueKind == JsonValueKind.Number
                    ? swProp.GetDouble() : 0.0;
                double ew = v.TryGetProperty("end_width", out var ewProp) && ewProp.ValueKind == JsonValueKind.Number
                    ? ewProp.GetDouble() : 0.0;
                pl.AddVertexAt(idx++, new Point2d(x, y), bulge, sw, ew);
            }

            pl.Closed = item.TryGetProperty("closed", out var cl) && cl.ValueKind == JsonValueKind.True;
            if (item.TryGetProperty("elevation", out var el) && el.ValueKind == JsonValueKind.Number)
                pl.Elevation = el.GetDouble();
            if (layer is not null) pl.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) pl.ColorIndex = aci;

            ms.AppendEntity(pl);
            tr.AddNewlyCreatedDBObject(pl, true);
            var h = pl.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(pl);
        }
    }

    private static void HandleCreateCircles(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("circles", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_circles missing 'circles' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var center = ReadPoint(item, "center");
            double radius = item.GetProperty("radius").GetDouble();
            if (!double.IsFinite(radius) || radius <= 1e-6)
                throw new BridgeException("INVALID_GEOMETRY", $"Invalid circle radius: {radius}.");

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            var circle = new Circle(center, Vector3d.ZAxis, radius);
            if (layer is not null) circle.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) circle.ColorIndex = aci;

            ms.AppendEntity(circle);
            tr.AddNewlyCreatedDBObject(circle, true);
            var h = circle.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(circle);
        }
    }

    private static void HandleCreateArcs(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("arcs", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_arcs missing 'arcs' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var center = ReadPoint(item, "center");
            double radius = item.GetProperty("radius").GetDouble();
            double startAngle = item.GetProperty("start_angle_rad").GetDouble();
            double endAngle = item.GetProperty("end_angle_rad").GetDouble();
            if (!double.IsFinite(radius) || radius <= 1e-6)
                throw new BridgeException("INVALID_GEOMETRY", $"Invalid arc radius: {radius}.");

            var normal = Vector3d.ZAxis;
            if (item.TryGetProperty("normal", out var nElem) && nElem.ValueKind == JsonValueKind.Object)
            {
                var np = ReadPointValue(nElem);
                var nv = new Vector3d(np.X, np.Y, np.Z);
                if (nv.Length > 1e-9) normal = nv.GetNormal();
            }

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            var arc = new Arc(center, normal, radius, startAngle, endAngle);
            if (layer is not null) arc.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) arc.ColorIndex = aci;

            ms.AppendEntity(arc);
            tr.AddNewlyCreatedDBObject(arc, true);
            var h = arc.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(arc);
        }
    }

    private static void HandleCreateSplines(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("splines", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_splines missing 'splines' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            if (!item.TryGetProperty("fit_points", out var fpArr) || fpArr.ValueKind != JsonValueKind.Array)
                throw new BridgeException("INVALID_PARAMETERS", "Spline missing 'fit_points' array.");

            var pts = new Point3dCollection();
            foreach (var p in fpArr.EnumerateArray())
            {
                pts.Add(ReadPointValue(p));
            }
            if (pts.Count < 2)
                throw new BridgeException("INVALID_GEOMETRY", "Spline requires at least 2 fit points.");

            int degree = item.TryGetProperty("degree", out var degProp) && degProp.TryGetInt32(out var dVal)
                ? Math.Clamp(dVal, 1, 11) : 3;
            bool closed = item.TryGetProperty("closed", out var clProp) && clProp.ValueKind == JsonValueKind.True;
            if (closed && pts.Count >= 3 && !pts[0].IsEqualTo(pts[pts.Count - 1]))
            {
                pts.Add(pts[0]);
            }

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            var spline = new Spline(pts, degree, 0.0);
            if (layer is not null) spline.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) spline.ColorIndex = aci;

            ms.AppendEntity(spline);
            tr.AddNewlyCreatedDBObject(spline, true);
            var h = spline.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(spline);
        }
    }

    private static ObjectId ResolveExistingTextStyle(Database db, Transaction tr, string? styleName)
    {
        if (string.IsNullOrWhiteSpace(styleName)) return db.Textstyle;
        var clean = styleName.Trim();
        var tst = (TextStyleTable)tr.GetObject(db.TextStyleTableId, OpenMode.ForRead);
        if (!tst.Has(clean))
        {
            throw new BridgeException("INVALID_PARAMETERS", $"TextStyle '{clean}' was not found in the active drawing.");
        }
        return tst[clean];
    }

    private static void ApplyDbTextAlignment(DBText dbt, Database db, Point3d pos, string? alignment)
    {
        var key = (alignment ?? "left").Trim().ToLowerInvariant();
        if (key == "left")
        {
            dbt.HorizontalMode = TextHorizontalMode.TextLeft;
            dbt.VerticalMode = TextVerticalMode.TextBase;
            dbt.Position = pos;
            return;
        }

        (TextHorizontalMode hMode, TextVerticalMode vMode) = key switch
        {
            "center" => (TextHorizontalMode.TextCenter, TextVerticalMode.TextBase),
            "right" => (TextHorizontalMode.TextRight, TextVerticalMode.TextBase),
            "middle" => (TextHorizontalMode.TextMid, TextVerticalMode.TextBase),
            "middle_center" => (TextHorizontalMode.TextCenter, TextVerticalMode.TextVerticalMid),
            "top_left" => (TextHorizontalMode.TextLeft, TextVerticalMode.TextTop),
            "top_center" => (TextHorizontalMode.TextCenter, TextVerticalMode.TextTop),
            "top_right" => (TextHorizontalMode.TextRight, TextVerticalMode.TextTop),
            "middle_left" => (TextHorizontalMode.TextLeft, TextVerticalMode.TextVerticalMid),
            "middle_right" => (TextHorizontalMode.TextRight, TextVerticalMode.TextVerticalMid),
            "bottom_left" => (TextHorizontalMode.TextLeft, TextVerticalMode.TextBottom),
            "bottom_center" => (TextHorizontalMode.TextCenter, TextVerticalMode.TextBottom),
            "bottom_right" => (TextHorizontalMode.TextRight, TextVerticalMode.TextBottom),
            _ => (TextHorizontalMode.TextLeft, TextVerticalMode.TextBase)
        };

        dbt.HorizontalMode = hMode;
        dbt.VerticalMode = vMode;
        dbt.Position = pos;
        dbt.AlignmentPoint = pos;
        dbt.AdjustAlignment(db);
    }

    private static void HandleCreateTexts(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("texts", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_texts missing 'texts' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var content = item.GetProperty("content").GetString() ?? string.Empty;
            var pos = ReadPoint(item, "position");
            double height = item.GetProperty("height").GetDouble();
            double rot = item.TryGetProperty("rotation_rad", out var rp) && rp.ValueKind == JsonValueKind.Number
                ? rp.GetDouble() : 0.0;
            var styleId = ResolveExistingTextStyle(db, tr, ReadOptionalString(item, "text_style"));
            var alignment = ReadOptionalString(item, "alignment");
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            var dbt = new DBText();
            dbt.SetDatabaseDefaults(db);
            dbt.TextString = content;
            dbt.Height = height;
            dbt.Rotation = rot;
            dbt.TextStyleId = styleId;
            dbt.Position = pos;
            if (layer is not null) dbt.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) dbt.ColorIndex = aci;

            ms.AppendEntity(dbt);
            tr.AddNewlyCreatedDBObject(dbt, true);
            ApplyDbTextAlignment(dbt, db, pos, alignment);
            if (item.TryGetProperty("placement_guard", out var tGuard) && tGuard.ValueKind == JsonValueKind.Object)
                EnforcePlacementGuardInTransaction(db, tr, dbt, tGuard, ctx);

            var h = dbt.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(dbt);
        }
    }

    private static bool IsLegacyVnNonUnicodeFont(string typeFace, string fileName)
    {
        var tf = (typeFace ?? string.Empty).Trim().ToLowerInvariant();
        var fn = (fileName ?? string.Empty).Trim().ToLowerInvariant();
        return tf.StartsWith("vni") || tf.StartsWith(".vn") || tf.StartsWith("vn-") || tf.StartsWith("uvn")
            || tf.Contains("vni-") || tf.Contains(".vn")
            || fn.StartsWith("vni") || fn.StartsWith(".vn") || fn.StartsWith("vns") || fn.StartsWith("vn_")
            || fn.EndsWith("txt.shx") || fn.EndsWith("simplex.shx") || fn.EndsWith("romans.shx");
    }

    private static ObjectId ResolveUnicodeFriendlyTextStyle(Database db, Transaction tr, string? requestedStyle, string content)
    {
        if (!string.IsNullOrWhiteSpace(requestedStyle))
            return ResolveExistingTextStyle(db, tr, requestedStyle);

        var activeId = db.Textstyle;
        bool hasNonAscii = false;
        foreach (char c in content) { if (c > 127) { hasNonAscii = true; break; } }
        if (!hasNonAscii) return activeId;

        try
        {
            var tst = (TextStyleTable)tr.GetObject(db.TextStyleTableId, OpenMode.ForRead);
            if (activeId.IsValid && tr.GetObject(activeId, OpenMode.ForRead) is TextStyleTableRecord curRec)
            {
                var curTf = curRec.Font.TypeFace ?? string.Empty;
                var curFn = curRec.FileName ?? string.Empty;
                if (!string.IsNullOrWhiteSpace(curTf) && !IsLegacyVnNonUnicodeFont(curTf, curFn))
                    return activeId;
            }
            // Prefer an existing true Unicode TTF TextStyle in the drawing (NEVER VNI-Times / .VnArial legacy fonts!)
            foreach (ObjectId sid in tst)
            {
                if (sid.IsErased) continue;
                if (tr.GetObject(sid, OpenMode.ForRead) is TextStyleTableRecord rec && !string.IsNullOrWhiteSpace(rec.Font.TypeFace))
                {
                    var tf = rec.Font.TypeFace.ToLowerInvariant();
                    var fn = rec.FileName ?? string.Empty;
                    if (IsLegacyVnNonUnicodeFont(tf, fn)) continue;
                    if (tf.Contains("arial") || tf.Contains("tahoma") || tf.Contains("segoe") || tf.Contains("times") || tf.Contains("calibri"))
                        return sid;
                }
            }
        }
        catch { }
        return activeId;
    }

    private static void HandleCreateMLeaders(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("mleaders", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_mleaders missing 'mleaders' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var content = item.GetProperty("content").GetString() ?? string.Empty;
            var arrowPt = ReadPoint(item, "arrow_point");
            var textPos = ReadPoint(item, "text_position");
            double height = item.GetProperty("text_height").GetDouble();
            double gap = item.TryGetProperty("landing_gap", out var gp) && gp.ValueKind == JsonValueKind.Number
                ? gp.GetDouble() : Math.Max(height * 0.8, 80.0);
            var styleId = ResolveUnicodeFriendlyTextStyle(db, tr, ReadOptionalString(item, "text_style"), content);
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            var ml = new MLeader();
            ml.SetDatabaseDefaults(db);
            ml.ContentType = ContentType.MTextContent;
            ml.ArrowSize = Math.Max(height * 0.70, 50.0);
            ml.EnableDogleg = true;
            ml.DoglegLength = gap;
            ml.LandingGap = Math.Max(height * 0.25, 20.0);

            var anchorSide = ReadOptionalString(item, "text_anchor_side")?.Trim().ToLowerInvariant();
            bool anchorRight = anchorSide switch
            {
                "right" => true,
                "left" => false,
                _ => arrowPt.X > textPos.X
            };

            var mt = new MText();
            mt.SetDatabaseDefaults(db);
            mt.Contents = content;
            mt.TextHeight = height;
            mt.TextStyleId = styleId;
            mt.Width = 0.0;
            mt.Location = textPos;
            mt.Attachment = anchorRight ? AttachmentPoint.MiddleRight : AttachmentPoint.MiddleLeft;
            ml.MText = mt;
            ml.TextAlignmentType = anchorRight ? TextAlignmentType.RightAlignment : TextAlignmentType.LeftAlignment;

            var waypoints = new List<Point3d>();
            if (item.TryGetProperty("waypoints", out var wpArr) && wpArr.ValueKind == JsonValueKind.Array)
            {
                foreach (var wpEl in wpArr.EnumerateArray())
                {
                    if (wpEl.ValueKind == JsonValueKind.Object)
                    {
                        waypoints.Add(new Point3d(
                            wpEl.GetProperty("x").GetDouble(),
                            wpEl.GetProperty("y").GetDouble(),
                            wpEl.TryGetProperty("z", out var zp) && zp.ValueKind == JsonValueKind.Number ? zp.GetDouble() : arrowPt.Z));
                    }
                }
            }

            int ldrIdx = ml.AddLeader();
            int lineIdx = ml.AddLeaderLine(ldrIdx);
            ml.AddFirstVertex(lineIdx, arrowPt);
            foreach (var wp in waypoints)
            {
                ml.AddLastVertex(lineIdx, wp);
            }
            double dogX = anchorRight ? (textPos.X + gap) : (textPos.X - gap);
            ml.AddLastVertex(lineIdx, new Point3d(dogX, textPos.Y, textPos.Z));
            ml.SetDogleg(ldrIdx, anchorRight ? -Vector3d.XAxis : Vector3d.XAxis);
            ml.SetLastVertex(lineIdx, new Point3d(dogX, textPos.Y, textPos.Z));
            ml.TextLocation = textPos;

            if (layer is not null) ml.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) ml.ColorIndex = aci;

            ms.AppendEntity(ml);
            tr.AddNewlyCreatedDBObject(ml, true);

            // Auto-align actual AutoCAD MText vertical extents onto `textPos.Y` regardless of active MLeaderStyle
            // (`AttachmentTopOfTopLine` vs `AttachmentMiddle`) so landing text stays strictly inside the planned pocket!
            try
            {
                var initMt = ml.MText;
                if (initMt is not null)
                {
                    var ext0 = initMt.GeometricExtents;
                    double dy = textPos.Y - 0.5 * (ext0.MinPoint.Y + ext0.MaxPoint.Y);
                    if (double.IsFinite(dy) && Math.Abs(dy) > 1.0 && Math.Abs(dy) < height * 4.0)
                    {
                        ml.SetLastVertex(lineIdx, new Point3d(dogX, textPos.Y + dy, textPos.Z));
                        ml.TextLocation = new Point3d(textPos.X, textPos.Y + dy, textPos.Z);
                    }
                }
            }
            catch { }

            if (item.TryGetProperty("placement_guard", out var mlGuard) && mlGuard.ValueKind == JsonValueKind.Object)
            {
                // Verify BOTH the MLeader landing MText box AND (when check_leader_path != false) EVERY leader segment
                // (including multi-segment waypoints) against DIM, TEXT, MTEXT, MLeader, symbols, and non-target geometry!
                BoundingBox3DDto? textBoxBounds = null;
                Point3d actualDoglegPt = new Point3d(dogX, textPos.Y, textPos.Z);
                Point3d actualTextPt = textPos;
                try
                {
                    var curMt = ml.MText;
                    if (curMt is not null)
                    {
                        var ext = curMt.GeometricExtents;
                        textBoxBounds = new BoundingBox3DDto
                        {
                            Min = ReadHandlers.ToDto(ext.MinPoint),
                            Max = ReadHandlers.ToDto(ext.MaxPoint)
                        };
                    }
                    actualTextPt = ml.TextLocation;
                    actualDoglegPt = new Point3d(dogX, actualTextPt.Y, actualTextPt.Z);
                }
                catch { }
                if (textBoxBounds is null)
                {
                    double estW = Math.Max(content.Length, 2) * height * 0.95 + height;
                    double minX = anchorRight ? (textPos.X - estW) : textPos.X;
                    double maxX = anchorRight ? textPos.X : (textPos.X + estW);
                    textBoxBounds = new BoundingBox3DDto
                    {
                        Min = new Point3DDto { X = minX, Y = textPos.Y - height * 0.8, Z = textPos.Z },
                        Max = new Point3DDto { X = maxX, Y = textPos.Y + height * 0.8, Z = textPos.Z }
                    };
                }

                bool checkLeaderPath = !(item.TryGetProperty("check_leader_path", out var clp) && clp.ValueKind == JsonValueKind.False);
                List<(Point3d A, Point3d B)>? leaderSegs = null;
                HashSet<string>? targetBoundaryHandles = null;
                if (checkLeaderPath)
                {
                    var chain = new List<Point3d>(waypoints.Count + 3) { arrowPt };
                    chain.AddRange(waypoints);
                    chain.Add(actualDoglegPt);
                    chain.Add(actualTextPt);
                    leaderSegs = new List<(Point3d, Point3d)>(chain.Count - 1);
                    for (int sIdx = 0; sIdx < chain.Count - 1; sIdx++)
                        leaderSegs.Add((chain[sIdx], chain[sIdx + 1]));
                    if (item.TryGetProperty("target_room_boundary_handles", out var tbh) && tbh.ValueKind == JsonValueKind.Array)
                    {
                        targetBoundaryHandles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                        foreach (var hh in tbh.EnumerateArray())
                        {
                            if (hh.ValueKind == JsonValueKind.String && !string.IsNullOrWhiteSpace(hh.GetString()))
                                targetBoundaryHandles.Add(hh.GetString()!.Trim());
                        }
                    }
                }
                EnforcePlacementGuardInTransaction(db, tr, ml, mlGuard, ctx, null, textBoxBounds, leaderSegs, targetBoundaryHandles);
            }

            var h = ml.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(ml);
        }
    }

    private static void HandleCreateMTexts(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("mtexts", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_mtexts missing 'mtexts' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var content = item.GetProperty("content").GetString() ?? string.Empty;
            var pos = ReadPoint(item, "position");
            double height = item.GetProperty("height").GetDouble();
            double rot = item.TryGetProperty("rotation_rad", out var rp) && rp.ValueKind == JsonValueKind.Number
                ? rp.GetDouble() : 0.0;
            double? width = item.TryGetProperty("width", out var wp) && wp.ValueKind == JsonValueKind.Number
                ? wp.GetDouble() : null;
            var styleId = ResolveExistingTextStyle(db, tr, ReadOptionalString(item, "text_style"));
            var attach = (ReadOptionalString(item, "attachment") ?? "top_left").Trim().ToLowerInvariant();
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            var mt = new MText();
            mt.SetDatabaseDefaults(db);
            mt.Contents = content;
            mt.Location = pos;
            mt.TextHeight = height;
            mt.Rotation = rot;
            mt.TextStyleId = styleId;
            if (width.HasValue) mt.Width = width.Value;
            mt.Attachment = attach switch
            {
                "top_center" => AttachmentPoint.TopCenter,
                "top_right" => AttachmentPoint.TopRight,
                "middle_left" => AttachmentPoint.MiddleLeft,
                "middle_center" => AttachmentPoint.MiddleCenter,
                "middle_right" => AttachmentPoint.MiddleRight,
                "bottom_left" => AttachmentPoint.BottomLeft,
                "bottom_center" => AttachmentPoint.BottomCenter,
                "bottom_right" => AttachmentPoint.BottomRight,
                _ => AttachmentPoint.TopLeft
            };
            if (layer is not null) mt.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) mt.ColorIndex = aci;

            ms.AppendEntity(mt);
            tr.AddNewlyCreatedDBObject(mt, true);
            if (item.TryGetProperty("placement_guard", out var mtGuard) && mtGuard.ValueKind == JsonValueKind.Object)
                EnforcePlacementGuardInTransaction(db, tr, mt, mtGuard, ctx);

            var h = mt.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(mt);
        }
    }

    private static void HandleCreateHatches(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("hatches", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_hatches missing 'hatches' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var patternName = (item.GetProperty("pattern_name").GetString() ?? "SOLID").Trim();
            double scale = item.TryGetProperty("scale", out var sp) && sp.ValueKind == JsonValueKind.Number
                ? sp.GetDouble() : 1.0;
            double angle = item.TryGetProperty("angle_rad", out var ap) && ap.ValueKind == JsonValueKind.Number
                ? ap.GetDouble() : 0.0;
            bool associative = !item.TryGetProperty("associative", out var assocProp) || assocProp.ValueKind != JsonValueKind.False;
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            var outerIds = new ObjectIdCollection();
            if (!item.TryGetProperty("outer_boundary_handles", out var obArr) || obArr.ValueKind != JsonValueKind.Array)
                throw new BridgeException("INVALID_PARAMETERS", "Hatch missing 'outer_boundary_handles'.");
            foreach (var hElem in obArr.EnumerateArray())
            {
                var rawH = hElem.GetString() ?? string.Empty;
                if (!ReadHandlers.TryParseHandle(rawH, out var hv) || !db.TryGetObjectId(hv, out var oid) || oid.IsNull || oid.IsErased)
                    throw new BridgeException("HANDLE_NOT_FOUND", $"Hatch outer boundary handle '{rawH}' was not found.", handle: rawH);
                outerIds.Add(oid);
            }
            if (outerIds.Count == 0)
                throw new BridgeException("INVALID_PARAMETERS", "Hatch requires at least 1 outer boundary handle.");

            var islandLoops = new List<ObjectIdCollection>();
            if (item.TryGetProperty("island_boundary_handles", out var ibArr) && ibArr.ValueKind == JsonValueKind.Array)
            {
                foreach (var loopElem in ibArr.EnumerateArray())
                {
                    if (loopElem.ValueKind != JsonValueKind.Array) continue;
                    var loopIds = new ObjectIdCollection();
                    foreach (var hElem in loopElem.EnumerateArray())
                    {
                        var rawH = hElem.GetString() ?? string.Empty;
                        if (!ReadHandlers.TryParseHandle(rawH, out var hv) || !db.TryGetObjectId(hv, out var oid) || oid.IsNull || oid.IsErased)
                            throw new BridgeException("HANDLE_NOT_FOUND", $"Hatch island boundary handle '{rawH}' was not found.", handle: rawH);
                        loopIds.Add(oid);
                    }
                    if (loopIds.Count > 0) islandLoops.Add(loopIds);
                }
            }

            var hatch = new Hatch();
            ms.AppendEntity(hatch);
            tr.AddNewlyCreatedDBObject(hatch, true);
            hatch.SetDatabaseDefaults(db);
            hatch.HatchObjectType = HatchObjectType.HatchObject;
            hatch.HatchStyle = HatchStyle.Normal;
            if (layer is not null) hatch.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) hatch.ColorIndex = aci;

            hatch.SetHatchPattern(HatchPatternType.PreDefined, patternName);
            if (!string.Equals(patternName, "SOLID", StringComparison.OrdinalIgnoreCase))
            {
                hatch.PatternScale = scale;
                hatch.PatternAngle = angle;
                hatch.SetHatchPattern(HatchPatternType.PreDefined, patternName);
            }
            hatch.Associative = associative;
            hatch.AppendLoop(HatchLoopTypes.External, outerIds);
            foreach (var island in islandLoops)
            {
                hatch.AppendLoop(HatchLoopTypes.Default, island);
            }
            hatch.EvaluateHatch(true);

            var h = hatch.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(hatch);
        }
    }

    private static void HandleCreateDimensions(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("dimensions", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_dimensions missing 'dimensions' array.");

        var dst = (DimStyleTable)tr.GetObject(db.DimStyleTableId, OpenMode.ForRead);
        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var kind = (ReadOptionalString(item, "dim_kind") ?? "linear").Trim().ToLowerInvariant();
            var p1 = ReadPoint(item, "point1");
            var p2 = ReadPoint(item, "point2");
            var dimPt = ReadPoint(item, "dim_line_point");
            double rot = item.TryGetProperty("rotation_rad", out var rp) && rp.ValueKind == JsonValueKind.Number
                ? rp.GetDouble() : 0.0;
            var styleName = ReadOptionalString(item, "dim_style");
            var textOverride = ReadOptionalString(item, "text_override") ?? string.Empty;
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            ObjectId dimStyleId = db.Dimstyle;
            if (!string.IsNullOrWhiteSpace(styleName))
            {
                var cleanStyle = styleName.Trim();
                if (!dst.Has(cleanStyle))
                    throw new BridgeException("INVALID_PARAMETERS", $"DimStyle '{cleanStyle}' was not found in the active drawing.");
                dimStyleId = dst[cleanStyle];
            }

            Dimension dim = kind == "aligned"
                ? new AlignedDimension(p1, p2, dimPt, textOverride, dimStyleId)
                : new RotatedDimension(rot, p1, p2, dimPt, textOverride, dimStyleId);

            dim.SetDatabaseDefaults(db);
            dim.DimensionStyle = dimStyleId;
            if (layer is not null) dim.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) dim.ColorIndex = aci;

            ms.AppendEntity(dim);
            tr.AddNewlyCreatedDBObject(dim, true);
            dim.RecomputeDimensionBlock(true);
            if (item.TryGetProperty("placement_guard", out var dimGuard) && dimGuard.ValueKind == JsonValueKind.Object)
                EnforcePlacementGuardInTransaction(db, tr, dim, dimGuard, ctx);

            var h = dim.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(dim);
        }
    }

    private static void HandleInsertBlocks(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("blocks", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "insert_blocks missing 'blocks' array.");

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var blockName = (item.GetProperty("block_name").GetString() ?? string.Empty).Trim();
            if (!bt.Has(blockName))
                throw new BridgeException("HANDLE_NOT_FOUND", $"Block definition '{blockName}' was not found in the active drawing.");

            var btrId = bt[blockName];
            var btr = (BlockTableRecord)tr.GetObject(btrId, OpenMode.ForRead);
            if (btr.IsLayout)
                throw new BridgeException("INVALID_PARAMETERS", $"Block '{blockName}' is a layout block and cannot be inserted.");

            var ins = ReadPoint(item, "insertion");
            double rot = item.TryGetProperty("rotation_rad", out var rp) && rp.ValueKind == JsonValueKind.Number
                ? rp.GetDouble() : 0.0;
            var scale = new Scale3d(1.0, 1.0, 1.0);
            if (item.TryGetProperty("scale", out var scElem) && scElem.ValueKind == JsonValueKind.Object)
            {
                var scPt = ReadPointValue(scElem);
                scale = new Scale3d(scPt.X, scPt.Y, scPt.Z == 0.0 ? 1.0 : scPt.Z);
            }

            var attrs = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            if (item.TryGetProperty("attributes", out var attrElem) && attrElem.ValueKind == JsonValueKind.Object)
            {
                foreach (var prop in attrElem.EnumerateObject())
                {
                    if (prop.Value.ValueKind == JsonValueKind.String)
                        attrs[prop.Name] = prop.Value.GetString() ?? string.Empty;
                }
            }

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            var br = new BlockReference(ins, btrId)
            {
                ScaleFactors = scale,
                Rotation = rot
            };
            br.SetDatabaseDefaults(db);
            if (layer is not null) br.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) br.ColorIndex = aci;

            ms.AppendEntity(br);
            tr.AddNewlyCreatedDBObject(br, true);

            // Instantiate AttributeReferences from every non-constant AttributeDefinition in the block
            foreach (ObjectId eid in btr)
            {
                if (eid.IsErased) continue;
                if (tr.GetObject(eid, OpenMode.ForRead, false) is AttributeDefinition attDef && !attDef.Constant)
                {
                    var attRef = new AttributeReference();
                    attRef.SetAttributeFromBlock(attDef, br.BlockTransform);
                    attRef.Position = attDef.Position.TransformBy(br.BlockTransform);
                    if (attrs.TryGetValue(attDef.Tag, out var val))
                    {
                        attRef.TextString = val;
                    }
                    br.AttributeCollection.AppendAttribute(attRef);
                    tr.AddNewlyCreatedDBObject(attRef, true);
                }
            }

            if (item.TryGetProperty("placement_guard", out var brGuard) && brGuard.ValueKind == JsonValueKind.Object)
                EnforcePlacementGuardInTransaction(db, tr, br, brGuard, ctx);

            var h = br.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(br, tr);
        }
    }

    private static void ValidateBlockSymbolName(string rawName, string label)
    {
        var name = rawName.Trim();
        if (string.IsNullOrWhiteSpace(name))
            throw new BridgeException("INVALID_PARAMETERS", $"{label} must not be empty.");
        if (name.Length > 255)
            throw new BridgeException("INVALID_PARAMETERS", $"{label} exceeds 255 characters.");
        if (name.StartsWith('*'))
            throw new BridgeException("INVALID_PARAMETERS", $"{label} '{name}' starts with '*' (reserved for anonymous/layout blocks).");
        var lower = name.ToLowerInvariant();
        if (lower == "model_space" || lower == "paper_space" || lower.StartsWith("paper_space"))
            throw new BridgeException("INVALID_PARAMETERS", $"{label} '{name}' is a reserved layout block name.");
        const string illegal = "<>/\\\":;?*|`=";
        foreach (char c in name)
        {
            if (char.IsControl(c) || illegal.IndexOf(c) >= 0)
                throw new BridgeException("INVALID_PARAMETERS", $"{label} '{name}' contains illegal CAD symbol character '{c}'.");
        }
    }

    private static Entity ResolveModelSpaceSourceForBlock(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        string rawHandle,
        bool requireUnlocked)
    {
        if (!ReadHandlers.TryParseHandle(rawHandle, out var handleVal) ||
            !db.TryGetObjectId(handleVal, out var objId) ||
            objId.IsNull ||
            objId.IsErased)
        {
            throw new BridgeException("HANDLE_NOT_FOUND", $"Entity handle '{rawHandle}' was not found.", handle: rawHandle);
        }
        if (tr.GetObject(objId, OpenMode.ForRead, false) is not Entity ent || ent.IsErased)
            throw new BridgeException("HANDLE_NOT_FOUND", $"Handle '{rawHandle}' is not an active Entity.", handle: rawHandle);

        if (ent.Database != db || ent.Layer.Contains('|'))
            throw new BridgeException("XREF_READ_ONLY", $"Entity '{rawHandle}' belongs to an Xref.", handle: rawHandle, layer: ent.Layer);

        if (ent.OwnerId != ms.ObjectId)
            throw new BridgeException("UNSUPPORTED_SPACE", $"Entity '{rawHandle}' is not in ModelSpace (PaperSpace/nested entities are out of scope).", handle: rawHandle);

        if (ent is BlockReference br && br.BlockTableRecord.IsValid)
        {
            if (tr.GetObject(br.BlockTableRecord, OpenMode.ForRead) is BlockTableRecord rbtr &&
                (rbtr.IsFromExternalReference || rbtr.IsFromOverlayReference))
            {
                throw new BridgeException("XREF_READ_ONLY", $"Entity '{rawHandle}' references an Xref block '{rbtr.Name}'.", handle: rawHandle, layer: ent.Layer);
            }
        }

        if (requireUnlocked)
        {
            var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
            if (lt.Has(ent.Layer))
            {
                var ltr = (LayerTableRecord)tr.GetObject(lt[ent.Layer], OpenMode.ForRead);
                if (ltr.IsLocked)
                    throw new BridgeException("LAYER_LOCKED", $"Entity '{rawHandle}' is on locked layer '{ent.Layer}'.", handle: rawHandle, layer: ent.Layer);
            }
            ent.UpgradeOpen();
        }
        return ent;
    }

    private static bool BlockGraphContains(
        Transaction tr,
        ObjectId startBtrId,
        ObjectId targetBtrId,
        HashSet<ObjectId> visited)
    {
        if (startBtrId == targetBtrId) return true;
        if (startBtrId.IsNull || startBtrId.IsErased || !visited.Add(startBtrId)) return false;
        if (tr.GetObject(startBtrId, OpenMode.ForRead, false) is not BlockTableRecord btr) return false;
        foreach (ObjectId eid in btr)
        {
            if (eid.IsNull || eid.IsErased) continue;
            if (tr.GetObject(eid, OpenMode.ForRead, false) is BlockReference br && !(br is Table))
            {
                var childId = br.DynamicBlockTableRecord.IsValid && !br.DynamicBlockTableRecord.IsErased
                    ? br.DynamicBlockTableRecord
                    : br.BlockTableRecord;
                if (BlockGraphContains(tr, childId, targetBtrId, visited))
                    return true;
            }
        }
        return false;
    }

    private static List<AttributeDefinition> CreateAttributeDefinitionsInBlock(
        Database db,
        Transaction tr,
        BlockTableRecord btr,
        JsonElement attArray,
        Point3d basePt,
        List<ObjectId>? addedMemberIds)
    {
        var created = new List<AttributeDefinition>();
        var seenTags = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var tst = (TextStyleTable)tr.GetObject(db.TextStyleTableId, OpenMode.ForRead);

        foreach (var item in attArray.EnumerateArray())
        {
            var tag = (item.TryGetProperty("tag", out var tp) ? tp.GetString() : null)?.Trim() ?? string.Empty;
            if (string.IsNullOrWhiteSpace(tag) || tag.Any(c => char.IsWhiteSpace(c) || char.IsControl(c)))
                throw new BridgeException("INVALID_PARAMETERS", $"Invalid attribute definition tag '{tag}'.");
            if (!seenTags.Add(tag))
                throw new BridgeException("INVALID_PARAMETERS", $"Duplicate attribute definition tag '{tag}'.");

            var prompt = (item.TryGetProperty("prompt", out var pp) && pp.ValueKind == JsonValueKind.String)
                ? (pp.GetString() ?? string.Empty) : string.Empty;
            var defVal = (item.TryGetProperty("default_value", out var dp) && dp.ValueKind == JsonValueKind.String)
                ? (dp.GetString() ?? string.Empty) : string.Empty;
            var rawPos = item.TryGetProperty("position", out var posElem) && posElem.ValueKind == JsonValueKind.Object
                ? ReadPointValue(posElem)
                : Point3d.Origin;
            bool isLocal = item.TryGetProperty("position_is_block_local", out var locElem) && locElem.ValueKind == JsonValueKind.True;
            var localPos = isLocal
                ? rawPos
                : new Point3d(rawPos.X - basePt.X, rawPos.Y - basePt.Y, rawPos.Z - basePt.Z);
            double height = item.TryGetProperty("height", out var hp) && hp.ValueKind == JsonValueKind.Number
                ? hp.GetDouble() : 200.0;
            if (!double.IsFinite(height) || height <= 0.0)
                throw new BridgeException("INVALID_GEOMETRY", $"Attribute definition '{tag}' height must be > 0.");
            double rot = item.TryGetProperty("rotation_rad", out var rp) && rp.ValueKind == JsonValueKind.Number
                ? rp.GetDouble() : 0.0;
            bool invisible = item.TryGetProperty("invisible", out var ip) && ip.ValueKind == JsonValueKind.True;

            var attDef = new AttributeDefinition
            {
                Tag = tag,
                Prompt = prompt,
                TextString = defVal,
                Position = localPos,
                Height = height,
                Rotation = rot,
                Invisible = invisible,
                Constant = false,
                Verifiable = false,
                Preset = false
            };
            attDef.SetDatabaseDefaults(db);
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            attDef.Layer = layer ?? "0";
            if (ReadOptionalInt(item, "color_index") is { } aci) attDef.ColorIndex = aci;
            var tsName = ReadOptionalString(item, "text_style");
            if (!string.IsNullOrWhiteSpace(tsName) && tst.Has(tsName))
                attDef.TextStyleId = tst[tsName];

            btr.AppendEntity(attDef);
            tr.AddNewlyCreatedDBObject(attDef, true);
            addedMemberIds?.Add(attDef.ObjectId);
            created.Add(attDef);
        }
        return created;
    }

    private static Entity CloneEntityIntoBlockDefinition(
        Entity srcEnt,
        BlockTableRecord targetBtr,
        Transaction tr,
        Matrix3d shiftMat)
    {
        var clone = srcEnt.Clone() as Entity
            ?? throw new BridgeException("TRANSACTION_FAILED", $"Entity '{srcEnt.Handle}' does not support Clone().", handle: srcEnt.Handle.ToString());
        clone.TransformBy(shiftMat);
        targetBtr.AppendEntity(clone);
        tr.AddNewlyCreatedDBObject(clone, true);

        // Preserve nested BlockReference attributes inside the block definition
        if (srcEnt is BlockReference srcBr && clone is BlockReference dstBr && srcBr.AttributeCollection.Count > 0)
        {
            foreach (ObjectId attId in srcBr.AttributeCollection)
            {
                if (attId.IsNull || attId.IsErased) continue;
                if (tr.GetObject(attId, OpenMode.ForRead, false) is not AttributeReference srcAtt) continue;
                if (srcAtt.Clone() is not AttributeReference dstAtt) continue;
                dstAtt.TransformBy(shiftMat);
                dstBr.AttributeCollection.AppendAttribute(dstAtt);
                tr.AddNewlyCreatedDBObject(dstAtt, true);
            }
        }

        // Prevent block definition members from duplicating ModelSpace KTS_DATA_IDs
        var existingKts = ReadHandlers.TryReadKtsObjectId(srcEnt, tr);
        if (!string.IsNullOrWhiteSpace(existingKts))
        {
            WriteXrecordString(clone, tr, ReadHandlers.KtsDataIdKey, Guid.NewGuid().ToString("D"));
            WriteXrecordString(clone, tr, KtsParentIdKey, existingKts);
        }
        return clone;
    }

    private static void HandleCreateBlockDefinition(
        Database db,
        Transaction tr,
        BlockTable bt,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        List<string> deletedHandles,
        List<string> createdBlocks,
        List<(ObjectId BlockId, string Name)> createdBlockJournal,
        List<HandleLineageMappingDto> handleMappings,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("block", out var blkSpec) || blkSpec.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", "create_block_definition missing 'block' object.");

        var name = (blkSpec.TryGetProperty("name", out var np) ? np.GetString() : null)?.Trim() ?? string.Empty;
        ValidateBlockSymbolName(name, "Block name");
        if (bt.Has(name))
        {
            throw new BridgeException(
                "INVALID_PARAMETERS",
                $"Block definition '{name}' already exists; duplicate block names are rejected (overwriting is not allowed).");
        }

        var basePt = ReadPoint(blkSpec, "base_point");
        var desc = ReadOptionalString(blkSpec, "description") ?? string.Empty;
        bool replaceSource = blkSpec.TryGetProperty("replace_source_with_reference", out var rsr) && rsr.ValueKind == JsonValueKind.True;
        var explicitRefLayer = EnsureWritableLayer(db, tr, ReadOptionalString(blkSpec, "reference_layer"));

        if (!blkSpec.TryGetProperty("source_handles", out var shArr) || shArr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_block_definition missing 'source_handles' array.");

        var rawHandles = new List<string>();
        var seenHandles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var hElem in shArr.EnumerateArray())
        {
            var raw = (hElem.GetString() ?? string.Empty).Trim();
            if (string.IsNullOrWhiteSpace(raw))
                throw new BridgeException("INVALID_PARAMETERS", "create_block_definition contains empty source handle.");
            if (!seenHandles.Add(raw))
                throw new BridgeException("INVALID_PARAMETERS", $"Duplicate source handle '{raw}' in create_block_definition.", handle: raw);
            rawHandles.Add(raw);
        }
        if (rawHandles.Count == 0 || rawHandles.Count > 500)
            throw new BridgeException("INVALID_PARAMETERS", $"create_block_definition requires 1..=500 source_handles (got {rawHandles.Count}).");

        var sourceEntities = new List<Entity>(rawHandles.Count);
        foreach (var rawH in rawHandles)
        {
            ctx.ThrowIfCancelledOrExpired();
            sourceEntities.Add(ResolveModelSpaceSourceForBlock(db, tr, ms, rawH, requireUnlocked: replaceSource));
        }

        bt.UpgradeOpen();
        var newBtr = new BlockTableRecord
        {
            Name = name,
            Origin = Point3d.Origin,
            Comments = desc
        };
        var newBtrId = bt.Add(newBtr);
        tr.AddNewlyCreatedDBObject(newBtr, true);

        var shiftMat = Matrix3d.Displacement(new Vector3d(-basePt.X, -basePt.Y, -basePt.Z));
        foreach (var srcEnt in sourceEntities)
        {
            ctx.ThrowIfCancelledOrExpired();
            CloneEntityIntoBlockDefinition(srcEnt, newBtr, tr, shiftMat);
        }

        var createdAttDefs = new List<AttributeDefinition>();
        if (blkSpec.TryGetProperty("attribute_definitions", out var attArr) && attArr.ValueKind == JsonValueKind.Array)
        {
            createdAttDefs = CreateAttributeDefinitionsInBlock(db, tr, newBtr, attArr, basePt, null);
        }

        createdBlocks.Add(name);
        createdBlockJournal.Add((newBtrId, name));

        if (replaceSource)
        {
            var refLayer = explicitRefLayer ?? sourceEntities[0].Layer;
            foreach (var srcEnt in sourceEntities)
            {
                var sh = srcEnt.Handle.ToString();
                srcEnt.Erase(true);
                deletedHandles.Add(sh);
                postFingerprints[sh] = "ERASED";
            }

            var br = new BlockReference(basePt, newBtrId)
            {
                ScaleFactors = new Scale3d(1.0, 1.0, 1.0),
                Rotation = 0.0
            };
            br.SetDatabaseDefaults(db);
            br.Layer = refLayer;
            ms.AppendEntity(br);
            tr.AddNewlyCreatedDBObject(br, true);

            foreach (var attDef in createdAttDefs)
            {
                if (attDef.Constant) continue;
                var attRef = new AttributeReference();
                attRef.SetAttributeFromBlock(attDef, br.BlockTransform);
                attRef.Position = attDef.Position.TransformBy(br.BlockTransform);
                br.AttributeCollection.AppendAttribute(attRef);
                tr.AddNewlyCreatedDBObject(attRef, true);
            }

            var brH = br.Handle.ToString();
            createdHandles.Add(brH);
            postFingerprints[brH] = ComputeEntityFingerprint(br, tr);
            handleMappings.Add(new HandleLineageMappingDto
            {
                SourceHandle = sourceEntities[0].Handle.ToString(),
                NewHandles = new List<string> { brH },
                Operation = "create_block_definition",
                KtsIdReminted = false
            });
        }
    }

    private static void HandleEditBlockDefinition(
        Database db,
        Transaction tr,
        BlockTable bt,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> modifiedHandles,
        List<string> modifiedBlocks,
        List<BlockDefinitionSnapshot> modifiedBlockSnapshots,
        List<string> warnings,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("block", out var blkSpec) || blkSpec.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", "edit_block_definition missing 'block' object.");

        var name = (blkSpec.TryGetProperty("name", out var np) ? np.GetString() : null)?.Trim() ?? string.Empty;
        if (string.IsNullOrWhiteSpace(name))
            throw new BridgeException("INVALID_PARAMETERS", "edit_block_definition requires a non-empty block name.");
        if (name.StartsWith('*'))
            throw new BridgeException("INVALID_PARAMETERS", $"Block '{name}' is an anonymous/layout block and cannot be edited.");
        if (!bt.Has(name))
            throw new BridgeException("HANDLE_NOT_FOUND", $"Block definition '{name}' was not found.");

        var btrId = bt[name];
        var btr = (BlockTableRecord)tr.GetObject(btrId, OpenMode.ForRead);
        if (btr.IsFromExternalReference || btr.IsFromOverlayReference)
            throw new BridgeException("XREF_READ_ONLY", $"Block '{btr.Name}' is an external reference (Xref) and cannot be edited.");
        if (btr.IsAnonymous)
            throw new BridgeException("INVALID_PARAMETERS", $"Block '{btr.Name}' is an anonymous block and cannot be edited.");
        if (btr.IsLayout)
            throw new BridgeException("UNSUPPORTED_SPACE", $"Block '{btr.Name}' is a layout block (ModelSpace/PaperSpace) and cannot be edited.");
        if (btr.IsDynamicBlock)
            throw new BridgeException("INVALID_PARAMETERS", $"Block '{btr.Name}' is a dynamic block; editing dynamic blocks is out of scope.");

        var newName = ReadOptionalString(blkSpec, "new_name");
        bool hasDesc = blkSpec.TryGetProperty("description", out var descProp) && descProp.ValueKind == JsonValueKind.String;
        var newDesc = hasDesc ? (descProp.GetString() ?? string.Empty) : null;
        bool hasReplacement = blkSpec.TryGetProperty("replacement_handles", out var replArr) && replArr.ValueKind == JsonValueKind.Array;
        bool hasAttDefs = blkSpec.TryGetProperty("attribute_definitions", out var attArr) && attArr.ValueKind == JsonValueKind.Array;

        if (newName is null && !hasDesc && !hasReplacement && !hasAttDefs)
            throw new BridgeException("INVALID_PARAMETERS", "edit_block_definition requires at least one of new_name, description, replacement_handles, or attribute_definitions.");

        if (newName is not null)
        {
            ValidateBlockSymbolName(newName, "new_name");
            if (!string.Equals(newName, btr.Name, StringComparison.OrdinalIgnoreCase) && bt.Has(newName))
                throw new BridgeException("INVALID_PARAMETERS", $"Cannot rename block '{btr.Name}' to '{newName}': target block name already exists.");
        }

        bool hasBasePoint = blkSpec.TryGetProperty("base_point", out var bpElem) && bpElem.ValueKind == JsonValueKind.Object;
        if (hasReplacement && !hasBasePoint)
        {
            throw new BridgeException(
                "INVALID_PARAMETERS",
                "edit_block_definition requires explicit 'base_point' when 'replacement_handles' is provided (will not silently default to (0,0,0)).");
        }
        Point3d basePt = hasBasePoint ? ReadPointValue(bpElem) : Point3d.Origin;

        var replacementEntities = new List<Entity>();
        if (hasReplacement)
        {
            var seenHandles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var hElem in replArr.EnumerateArray())
            {
                var raw = (hElem.GetString() ?? string.Empty).Trim();
                if (string.IsNullOrWhiteSpace(raw))
                    throw new BridgeException("INVALID_PARAMETERS", "edit_block_definition contains empty replacement handle.");
                if (!seenHandles.Add(raw))
                    throw new BridgeException("INVALID_PARAMETERS", $"Duplicate replacement handle '{raw}' in edit_block_definition.", handle: raw);

                ctx.ThrowIfCancelledOrExpired();
                var ent = ResolveModelSpaceSourceForBlock(db, tr, ms, raw, requireUnlocked: false);
                if (ent is BlockReference rbr && !(rbr is Table))
                {
                    var refTargetId = rbr.DynamicBlockTableRecord.IsValid && !rbr.DynamicBlockTableRecord.IsErased
                        ? rbr.DynamicBlockTableRecord
                        : rbr.BlockTableRecord;
                    if (BlockGraphContains(tr, refTargetId, btrId, new HashSet<ObjectId>()))
                    {
                        throw new BridgeException(
                            "INVALID_PARAMETERS",
                            $"Block '{btr.Name}' cannot contain itself (replacement handle '{raw}' creates a direct or nested self-reference cycle).",
                            handle: raw);
                    }
                }
                replacementEntities.Add(ent);
            }
            if (replacementEntities.Count == 0 || replacementEntities.Count > 500)
                throw new BridgeException("INVALID_PARAMETERS", $"edit_block_definition replacement_handles requires 1..=500 handles (got {replacementEntities.Count}).");
        }

        var oldName = btr.Name;
        var oldDesc = btr.Comments ?? string.Empty;
        var finalName = newName ?? oldName;

        var erasedOldIds = new List<ObjectId>();
        var addedNewIds = new List<ObjectId>();
        var modifiedRefs = new List<BlockReferenceSyncSnapshot>();

        btr.UpgradeOpen();
        if (newName is not null && !string.Equals(newName, btr.Name, StringComparison.Ordinal))
            btr.Name = newName;
        if (newDesc is not null)
            btr.Comments = newDesc;

        // Collect existing BTR members before replacing
        var oldGeomIds = new List<ObjectId>();
        var oldAttIds = new List<ObjectId>();
        foreach (ObjectId eid in btr)
        {
            if (eid.IsNull || eid.IsErased) continue;
            var obj = tr.GetObject(eid, OpenMode.ForRead, false);
            if (obj is AttributeDefinition) oldAttIds.Add(eid);
            else oldGeomIds.Add(eid);
        }

        if (hasReplacement)
        {
            foreach (var oid in oldGeomIds)
            {
                if (tr.GetObject(oid, OpenMode.ForWrite, false) is DBObject oldObj && !oldObj.IsErased)
                {
                    oldObj.Erase(true);
                    erasedOldIds.Add(oid);
                }
            }
            var shiftMat = Matrix3d.Displacement(new Vector3d(-basePt.X, -basePt.Y, -basePt.Z));
            foreach (var srcEnt in replacementEntities)
            {
                ctx.ThrowIfCancelledOrExpired();
                var cloned = CloneEntityIntoBlockDefinition(srcEnt, btr, tr, shiftMat);
                addedNewIds.Add(cloned.ObjectId);
            }
        }

        if (hasAttDefs)
        {
            foreach (var oid in oldAttIds)
            {
                if (tr.GetObject(oid, OpenMode.ForWrite, false) is DBObject oldAtt && !oldAtt.IsErased)
                {
                    oldAtt.Erase(true);
                    erasedOldIds.Add(oid);
                }
            }
            CreateAttributeDefinitionsInBlock(db, tr, btr, attArr, basePt, addedNewIds);
        }

        // Gather active non-constant AttributeDefinitions currently inside the edited block definition
        var activeAttDefs = new List<AttributeDefinition>();
        foreach (ObjectId eid in btr)
        {
            if (eid.IsNull || eid.IsErased) continue;
            if (tr.GetObject(eid, OpenMode.ForRead, false) is AttributeDefinition ad && !ad.Constant)
                activeAttDefs.Add(ad);
        }

        // Sync every direct BlockReference across ModelSpace, PaperSpace layouts, and nested parent blocks:
        // NEVER alter Position/ScaleFactors/Rotation/Layer or delete/overwrite existing AttributeReference values!
        var refIds = btr.GetBlockReferenceIds(true, false);
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        var skippedLockedHandles = new List<string>();
        var skippedLockedTags = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (ObjectId refId in refIds)
        {
            ctx.ThrowIfCancelledOrExpired();
            if (refId.IsNull || refId.IsErased) continue;
            if (tr.GetObject(refId, OpenMode.ForRead, false) is not BlockReference br || br is Table || br.IsErased)
                continue;

            var brH = br.Handle.ToString();
            var origAttrs = new List<(ObjectId AttRefId, string Tag, string TextString)>();
            var existingTags = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (ObjectId attId in br.AttributeCollection)
            {
                if (attId.IsNull || attId.IsErased) continue;
                if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference ar && !ar.IsErased)
                {
                    origAttrs.Add((attId, ar.Tag, ar.TextString ?? string.Empty));
                    existingTags.Add(ar.Tag);
                }
            }

            var addedAttRefIds = new List<ObjectId>();
            bool layerLocked = lt.Has(br.Layer) && ((LayerTableRecord)tr.GetObject(lt[br.Layer], OpenMode.ForRead)).IsLocked;

            var missingDefs = activeAttDefs.Where(ad => !existingTags.Contains(ad.Tag)).ToList();
            if (missingDefs.Count > 0 && !layerLocked)
            {
                br.UpgradeOpen();
                foreach (var ad in missingDefs)
                {
                    var attRef = new AttributeReference();
                    attRef.SetAttributeFromBlock(ad, br.BlockTransform);
                    attRef.Position = ad.Position.TransformBy(br.BlockTransform);
                    br.AttributeCollection.AppendAttribute(attRef);
                    tr.AddNewlyCreatedDBObject(attRef, true);
                    addedAttRefIds.Add(attRef.ObjectId);
                }
            }
            else if (missingDefs.Count > 0 && layerLocked)
            {
                skippedLockedHandles.Add(brH);
                foreach (var md in missingDefs)
                {
                    if (!string.IsNullOrWhiteSpace(md.Tag))
                        skippedLockedTags.Add(md.Tag);
                }
            }

            if (!layerLocked)
            {
                if (!br.IsWriteEnabled) br.UpgradeOpen();
                br.RecordGraphicsModified(true);
            }

            modifiedRefs.Add(new BlockReferenceSyncSnapshot
            {
                BlockRefId = refId,
                Handle = brH,
                Position = br.Position,
                ScaleFactors = br.ScaleFactors,
                Rotation = br.Rotation,
                Layer = br.Layer,
                AddedAttributeRefIds = addedAttRefIds,
                OriginalAttributes = origAttrs
            });

            if (!modifiedHandles.Contains(brH, StringComparer.OrdinalIgnoreCase))
                modifiedHandles.Add(brH);
            postFingerprints[brH] = ComputeEntityFingerprint(br, tr);
        }

        if (skippedLockedHandles.Count > 0)
        {
            var tagsLabel = string.Join(", ", skippedLockedTags.OrderBy(t => t, StringComparer.OrdinalIgnoreCase));
            var handlesLabel = string.Join(", ", skippedLockedHandles);
            warnings.Add(
                $"edit_block_definition '{finalName}': skipped adding attribute tag(s) [{tagsLabel}] on {skippedLockedHandles.Count} BlockReference(s) residing on locked layer(s): {handlesLabel}. Unlock those layers to synchronize new attributes.");
        }

        modifiedBlocks.Add(finalName);
        modifiedBlockSnapshots.Add(new BlockDefinitionSnapshot
        {
            BlockTableRecordId = btrId,
            OldName = oldName,
            NewName = finalName,
            OldDescription = oldDesc,
            ErasedOldMemberIds = erasedOldIds,
            AddedNewMemberIds = addedNewIds,
            ModifiedReferences = modifiedRefs
        });
    }

    /// <summary>
    /// Dry-run table layout measurement inside a guaranteed-aborted AutoCAD transaction (`tr.Abort()`).
    /// Measures true post-GenerateLayout GeometricExtents & Position for either a new TableSpec (`table`)
    /// or an existing table (`existing_handle` + optional `table_update` / `translate`), NEVER mutating the DWG.
    /// </summary>
    public static MeasureTableLayoutResultDto MeasureTableLayout(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        string token = router.GetDrawingToken(db);

        using (doc.LockDocument())
        using (router.BeginDryRunReadOnly(db))
        using (var tr = db.TransactionManager.StartTransaction())
        {
            try
            {
                var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
                var tsDict = (DBDictionary)tr.GetObject(db.TableStyleDictionaryId, OpenMode.ForRead);

                Table table;
                if (paramsElem.TryGetProperty("existing_handle", out var ehProp) &&
                    ehProp.ValueKind == JsonValueKind.String &&
                    !string.IsNullOrWhiteSpace(ehProp.GetString()))
                {
                    var rawH = ehProp.GetString()!.Trim();
                    if (!ReadHandlers.TryParseHandle(rawH, out var hv) || !db.TryGetObjectId(hv, out var oid) || oid.IsNull || oid.IsErased)
                        throw new BridgeException("HANDLE_NOT_FOUND", $"Table handle '{rawH}' was not found.", handle: rawH);
                    if (tr.GetObject(oid, OpenMode.ForRead, false) is not Table existing)
                        throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawH}' is not an AcDbTable.", handle: rawH);

                    bool hasUpdate = paramsElem.TryGetProperty("table_update", out var updElem) && updElem.ValueKind == JsonValueKind.Object;
                    bool hasTranslate = paramsElem.TryGetProperty("translate", out var trElem) && trElem.ValueKind == JsonValueKind.Object;

                    if (!hasUpdate && !hasTranslate)
                    {
                        // Pure read-only measurement of an unmodified existing table — NEVER open ForWrite or touch ModelSpace!
                        table = existing;
                    }
                    else
                    {
                        // Clone existing table into ModelSpace inside the strictly aborted transaction so the real
                        // DWG table entity is NEVER dirtied or invalidated for deferred graphics regeneration.
                        var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForWrite);
                        table = existing.Clone() as Table
                            ?? throw new BridgeException("INVALID_GEOMETRY", $"Failed to clone AcDbTable '{rawH}' for dry-run layout measurement.");
                        ms.AppendEntity(table);
                        tr.AddNewlyCreatedDBObject(table, true);
                        if (hasUpdate)
                        {
                            ApplyTableSpecToEntity(db, tr, tsDict, table, updElem, isPartialUpdate: true);
                        }
                        if (hasTranslate)
                        {
                            var delta = ReadPointValue(trElem);
                            table.TransformBy(Matrix3d.Displacement(new Vector3d(delta.X, delta.Y, delta.Z)));
                        }
                        RebuildTableGraphics(table);
                    }
                }
                else if (paramsElem.TryGetProperty("table", out var tblElem) && tblElem.ValueKind == JsonValueKind.Object)
                {
                    var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForWrite);
                    table = new Table();
                    table.SetDatabaseDefaults(db);
                    ApplyTableSpecToEntity(db, tr, tsDict, table, tblElem, isPartialUpdate: false);
                    ms.AppendEntity(table);
                    tr.AddNewlyCreatedDBObject(table, true);
                    RebuildTableGraphics(table);
                }
                else
                {
                    throw new BridgeException("INVALID_PARAMETERS", "measure_table_layout requires either 'table' or 'existing_handle'.");
                }

                var bb = ReadHandlers.TryGetBounds(table)
                    ?? throw new BridgeException("INVALID_GEOMETRY", "AcDbTable produced unmeasurable GeometricExtents after GenerateLayout.");

                string styleName = "Standard";
                try
                {
                    foreach (DBDictionaryEntry entry in tsDict)
                    {
                        if (entry.Value == table.TableStyle) { styleName = entry.Key; break; }
                    }
                }
                catch { }

                var dto = new MeasureTableLayoutResultDto
                {
                    DrawingToken = token,
                    Position = ReadHandlers.ToDto(table.Position),
                    Bounds = bb,
                    Width = bb.Max.X - bb.Min.X,
                    Height = bb.Max.Y - bb.Min.Y,
                    NumRows = table.Rows.Count,
                    NumColumns = table.Columns.Count,
                    TableStyle = styleName,
                    Units = db.Insunits switch
                    {
                        UnitsValue.Inches => "inches",
                        UnitsValue.Feet => "feet",
                        UnitsValue.Millimeters => "millimeters",
                        UnitsValue.Centimeters => "centimeters",
                        UnitsValue.Meters => "meters",
                        _ => "unitless"
                    }
                };

                sw.Stop();
                ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
                return dto;
            }
            finally
            {
                // ALWAYS abort dry-run measurement transaction — ZERO DWG mutations!
                tr.Abort();
            }
        }
    }

    private static void RebuildTableGraphics(Table table)
    {
        try { table.SuppressRegenerateTable(false); } catch { }
        table.GenerateLayout();
        try { table.RecomputeTableBlock(true); } catch { }
        try { table.RecordGraphicsModified(true); } catch { }
    }

    private static CellAlignment ParseColumnAlignment(string? raw, CellAlignment fallback)
    {
        if (string.IsNullOrWhiteSpace(raw)) return fallback;
        return raw.Trim().ToLowerInvariant() switch
        {
            "center" or "middle_center" => CellAlignment.MiddleCenter,
            "right" or "middle_right" => CellAlignment.MiddleRight,
            "left" or "middle_left" => CellAlignment.MiddleLeft,
            _ => fallback
        };
    }

    private static void ApplyTableSpecToEntity(
        Database db,
        Transaction tr,
        DBDictionary tsDict,
        Table table,
        JsonElement item,
        bool isPartialUpdate)
    {
        var requestedStyle = ReadOptionalString(item, "table_style");
        if (!string.IsNullOrWhiteSpace(requestedStyle))
        {
            ObjectId styleId = ObjectId.Null;
            foreach (DBDictionaryEntry entry in tsDict)
            {
                if (string.Equals(entry.Key, requestedStyle.Trim(), StringComparison.OrdinalIgnoreCase))
                {
                    styleId = entry.Value;
                    break;
                }
            }
            if (styleId.IsNull)
                throw new BridgeException("INVALID_PARAMETERS", $"TableStyle '{requestedStyle}' was not found in the active drawing.");
            table.TableStyle = styleId;
        }
        else if (!isPartialUpdate)
        {
            table.TableStyle = db.Tablestyle;
        }

        if (item.TryGetProperty("position", out var posE) && posE.ValueKind == JsonValueKind.Object)
        {
            table.Position = ReadPointValue(posE);
        }
        else if (!isPartialUpdate)
        {
            throw new BridgeException("INVALID_PARAMETERS", "create_tables missing 'position'.");
        }

        var title = ReadOptionalString(item, "title");
        var headers = new List<string>();
        bool hasHeadersProp = item.TryGetProperty("headers", out var hdrArr) && hdrArr.ValueKind == JsonValueKind.Array;
        if (hasHeadersProp)
        {
            foreach (var hElem in hdrArr.EnumerateArray())
            {
                headers.Add(hElem.ValueKind == JsonValueKind.String ? (hElem.GetString() ?? string.Empty) : hElem.ToString());
            }
        }

        var rows = new List<List<string>>();
        bool hasRowsProp = item.TryGetProperty("rows", out var rowsArr) && rowsArr.ValueKind == JsonValueKind.Array;
        if (hasRowsProp)
        {
            foreach (var rowElem in rowsArr.EnumerateArray())
            {
                var rowCells = new List<string>();
                if (rowElem.ValueKind == JsonValueKind.Array)
                {
                    foreach (var cellElem in rowElem.EnumerateArray())
                    {
                        rowCells.Add(cellElem.ValueKind == JsonValueKind.String ? (cellElem.GetString() ?? string.Empty) : cellElem.ToString());
                    }
                }
                rows.Add(rowCells);
            }
        }

        double rowHeight = item.TryGetProperty("row_height", out var rhP) && rhP.ValueKind == JsonValueKind.Number
            ? rhP.GetDouble() : (isPartialUpdate && table.Rows.Count > 0 ? table.Rows[table.Rows.Count - 1].Height : 350.0);
        double colWidth = item.TryGetProperty("column_width", out var cwP) && cwP.ValueKind == JsonValueKind.Number
            ? cwP.GetDouble() : (isPartialUpdate && table.Columns.Count > 0 ? table.Columns[0].Width : 1800.0);
        double textHeight = item.TryGetProperty("text_height", out var thP) && thP.ValueKind == JsonValueKind.Number
            ? thP.GetDouble() : 150.0;

        var colWidths = new List<double>();
        if (item.TryGetProperty("column_widths", out var cwsArr) && cwsArr.ValueKind == JsonValueKind.Array)
        {
            foreach (var wElem in cwsArr.EnumerateArray())
            {
                if (wElem.ValueKind == JsonValueKind.Number) colWidths.Add(wElem.GetDouble());
            }
        }

        var colAligns = new List<string>();
        if (item.TryGetProperty("column_alignments", out var alignArr) && alignArr.ValueKind == JsonValueKind.Array)
        {
            foreach (var aElem in alignArr.EnumerateArray())
            {
                colAligns.Add(aElem.ValueKind == JsonValueKind.String ? (aElem.GetString() ?? "left") : "left");
            }
        }

        if (!isPartialUpdate || hasHeadersProp || hasRowsProp)
        {
            if (headers.Count == 0 || headers.Count > 32)
                throw new BridgeException("INVALID_PARAMETERS", "Table requires 1..=32 column headers.");

            bool hasTitle = !string.IsNullOrWhiteSpace(title);
            int totalRows = (hasTitle ? 1 : 0) + 1 + rows.Count;
            int totalCols = headers.Count;

            try { table.SuppressRegenerateTable(true); } catch { }
            try
            {
                if (isPartialUpdate && table.Rows.Count > 0 && table.Columns.Count > 1)
                {
                    try { table.UnmergeCells(CellRange.Create(table, 0, 0, 0, table.Columns.Count - 1)); } catch { }
                }

                if (!isPartialUpdate || table.Rows.Count != totalRows || table.Columns.Count != totalCols)
                {
                    table.SetSize(totalRows, totalCols);
                }

                // Set every column width directly through the modern Columns API (never mix legacy SetColumnWidth on existing tables!)
                for (int c = 0; c < totalCols; c++)
                {
                    double w = (c < colWidths.Count && colWidths[c] > 1e-4) ? colWidths[c] : colWidth;
                    table.Columns[c].Width = w;
                }

                // Set clean horizontal & vertical cell margins proportional to text height (prevents text touching grid borders on mm drawings with inch-default TableStyle)
                try
                {
                    double hCellMargin = Math.Max(textHeight * 0.55, 50.0);
                    double vCellMargin = Math.Max(textHeight * 0.25, 22.0);
                    for (int r = 0; r < totalRows; r++)
                    {
                        for (int c = 0; c < totalCols; c++)
                        {
                            table.Cells[r, c].Borders.Horizontal.Margin = hCellMargin;
                            table.Cells[r, c].Borders.Vertical.Margin = vCellMargin;
                        }
                    }
                }
                catch { }

                int rowOffset = 0;
                if (hasTitle)
                {
                    if (totalCols > 1)
                        table.MergeCells(CellRange.Create(table, 0, 0, 0, totalCols - 1));
                    table.Cells[0, 0].TextString = title!;
                    table.Cells[0, 0].TextHeight = textHeight * 1.25;
                    table.Cells[0, 0].Alignment = CellAlignment.MiddleCenter;
                    table.Rows[0].Height = rowHeight * 1.40;
                    rowOffset = 1;
                }

                for (int c = 0; c < totalCols; c++)
                {
                    table.Cells[rowOffset, c].TextString = headers[c];
                    table.Cells[rowOffset, c].TextHeight = textHeight;
                    table.Cells[rowOffset, c].Alignment = CellAlignment.MiddleCenter;
                }
                table.Rows[rowOffset].Height = rowHeight * 1.20;

                for (int r = 0; r < rows.Count; r++)
                {
                    int targetRow = rowOffset + 1 + r;
                    var rowData = rows[r];
                    for (int c = 0; c < totalCols; c++)
                    {
                        string val = c < rowData.Count ? rowData[c] : string.Empty;
                        table.Cells[targetRow, c].TextString = val;
                        table.Cells[targetRow, c].TextHeight = textHeight;
                        var align = c < colAligns.Count
                            ? ParseColumnAlignment(colAligns[c], CellAlignment.MiddleLeft)
                            : CellAlignment.MiddleLeft;
                        table.Cells[targetRow, c].Alignment = align;
                    }
                    table.Rows[targetRow].Height = rowHeight;
                }
            }
            finally
            {
                try { table.SuppressRegenerateTable(false); } catch { }
            }
        }
        else
        {
            // Partial style/width/height adjustment without replacing cell data
            for (int c = 0; c < Math.Min(colWidths.Count, table.Columns.Count); c++)
            {
                if (colWidths[c] > 1e-4) table.Columns[c].Width = colWidths[c];
            }
        }
    }

    private static (double MinX, double MinY, double MaxX, double MaxY) WorldBoundsToSheetRect(BoundingBox3DDto bb, double rotDeg)
    {
        if (Math.Abs(rotDeg) < 1e-9)
            return (bb.Min.X, bb.Min.Y, bb.Max.X, bb.Max.Y);
        double rad = -rotDeg * Math.PI / 180.0;
        double s = Math.Sin(rad), c = Math.Cos(rad);
        double[] xs = { bb.Min.X, bb.Max.X, bb.Max.X, bb.Min.X };
        double[] ys = { bb.Min.Y, bb.Min.Y, bb.Max.Y, bb.Max.Y };
        double mnX = double.PositiveInfinity, mnY = double.PositiveInfinity;
        double mxX = double.NegativeInfinity, mxY = double.NegativeInfinity;
        for (int i = 0; i < 4; i++)
        {
            double sx = xs[i] * c - ys[i] * s;
            double sy = xs[i] * s + ys[i] * c;
            if (sx < mnX) mnX = sx;
            if (sx > mxX) mxX = sx;
            if (sy < mnY) mnY = sy;
            if (sy > mxY) mxY = sy;
        }
        return (mnX, mnY, mxX, mxY);
    }

    /// <summary>
    /// Atomic in-transaction post-layout placement guard enforced before Commit().
    /// Measures actual post-GenerateLayout GeometricExtents of `placedEnt`, scans live ModelSpace obstacles
    /// inside the same transaction, and throws PLACEMENT_COLLISION (aborting the entire transaction!) if
    /// out-of-zone, incomplete scan, or colliding with any obstacle + clearance.
    /// </summary>
    private static bool SegmentIntersectsBox2D(Point3d a, Point3d b, BoundingBox3DDto box, double pad)
    {
        double minX = box.Min.X - pad;
        double maxX = box.Max.X + pad;
        double minY = box.Min.Y - pad;
        double maxY = box.Max.Y + pad;
        double dx = b.X - a.X;
        double dy = b.Y - a.Y;
        double t0 = 0.0, t1 = 1.0;
        double[] p = { -dx, dx, -dy, dy };
        double[] q = { a.X - minX, maxX - a.X, a.Y - minY, maxY - a.Y };
        for (int i = 0; i < 4; i++)
        {
            if (Math.Abs(p[i]) < 1e-12)
            {
                if (q[i] < -1e-6) return false;
            }
            else
            {
                double t = q[i] / p[i];
                if (p[i] < 0.0)
                {
                    if (t > t1 + 1e-9) return false;
                    if (t > t0) t0 = t;
                }
                else
                {
                    if (t < t0 - 1e-9) return false;
                    if (t < t1) t1 = t;
                }
            }
        }
        return t0 <= t1 + 1e-9;
    }

    private static bool IsStrictLeaderForbiddenObstacle(PlacementObstacleDto obs)
    {
        var et = (obs.EntityType ?? string.Empty).ToLowerInvariant();
        if (et is "dimension" or "text" or "m_text" or "m_leader" or "leader" or "table")
            return true;
        var lyr = (obs.Layer ?? string.Empty).ToUpperInvariant();
        if (lyr.Contains("DIM") || lyr.Contains("KICH") || lyr.Contains("TEXT") || lyr.Contains("GHICHU")
            || lyr.Contains("GHI CHU") || lyr.Contains("KIHIEU") || lyr.Contains("KI HIEU") || lyr.Contains("ANNO"))
            return true;
        if (et == "block_reference")
        {
            double w = obs.Bounds.Max.X - obs.Bounds.Min.X;
            double h = obs.Bounds.Max.Y - obs.Bounds.Min.Y;
            if (Math.Max(w, h) <= 950.0) return true; // door tags, grid bubbles, level symbols
        }
        return false;
    }

    private static void EnforcePlacementGuardInTransaction(
        Database db,
        Transaction tr,
        Entity placedEnt,
        JsonElement guardElem,
        RequestExecutionContext ctx,
        HashSet<string>? verifiedRelocatingHandles = null,
        BoundingBox3DDto? overrideBounds = null,
        List<(Point3d A, Point3d B)>? leaderPathSegments = null,
        HashSet<string>? targetRoomBoundaryHandles = null)
    {
        string ownerSpace = (ReadOptionalString(guardElem, "owner_space") ?? "model_space").Trim().ToLowerInvariant();
        if (!string.Equals(ownerSpace, "model_space", StringComparison.OrdinalIgnoreCase))
        {
            throw new BridgeException(
                "UNSUPPORTED_SPACE",
                $"Placement in '{ownerSpace}' is not supported; transaction aborted rather than falling back to ModelSpace.");
        }

        // P0.3 Plan-Confusion Write Lock (defense-in-depth inside AutoCAD transaction!)
        bool riskConfusion = guardElem.TryGetProperty("risk_of_plan_confusion", out var rcProp) && rcProp.ValueKind == JsonValueKind.True;
        bool archConfirmed = guardElem.TryGetProperty("architect_confirmed_confusion_override", out var acProp) && acProp.ValueKind == JsonValueKind.True;
        if (riskConfusion && !archConfirmed)
        {
            var cw = ReadOptionalString(guardElem, "confusion_warning") ?? "Placement risks confusion with another floor plan or design option.";
            throw new BridgeException(
                "HIGH_RISK_CONFIRMATION_REQUIRED",
                $"P0.3: Automatic DWG write blocked because risk_of_plan_confusion=true ({cw}). Architect must pick a non-confusing zone, use a dedicated schedule sheet, or explicitly confirm architect_confirmed_confusion_override=true.",
                handle: placedEnt.Handle.ToString());
        }

        if (!guardElem.TryGetProperty("approved_zone", out var azElem) || azElem.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", "placement_guard missing 'approved_zone'.");

        var zMin = ReadPoint(azElem, "min");
        var zMax = ReadPoint(azElem, "max");
        var zoneDto = new BoundingBox3DDto
        {
            Min = new Point3DDto { X = Math.Min(zMin.X, zMax.X), Y = Math.Min(zMin.Y, zMax.Y), Z = Math.Min(zMin.Z, zMax.Z) },
            Max = new Point3DDto { X = Math.Max(zMin.X, zMax.X), Y = Math.Max(zMin.Y, zMax.Y), Z = Math.Max(zMin.Z, zMax.Z) }
        };

        double clearance = guardElem.TryGetProperty("clearance", out var clP) && clP.ValueKind == JsonValueKind.Number
            ? clP.GetDouble() : 0.0;
        if (!double.IsFinite(clearance) || clearance <= 0.0)
            throw new BridgeException("INVALID_GEOMETRY", $"placement_guard.clearance ({clearance}) must be finite and > 0.");

        double rotDeg = guardElem.TryGetProperty("sheet_rotation_deg", out var rP) && rP.ValueKind == JsonValueKind.Number
            ? rP.GetDouble() : 0.0;

        string selfHandle = placedEnt.Handle.ToString();
        var exclude = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { selfHandle };
        if (guardElem.TryGetProperty("exclude_handles", out var exArr) && exArr.ValueKind == JsonValueKind.Array)
        {
            foreach (var h in exArr.EnumerateArray())
            {
                if (h.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(h.GetString())) continue;
                var eh = h.GetString()!.Trim();
                // P0.2 Strict exclude_handles Governance: NEVER allow arbitrary obstacle handles to bypass collision detection!
                bool allowed = string.Equals(eh, selfHandle, StringComparison.OrdinalIgnoreCase)
                    || (verifiedRelocatingHandles is not null && verifiedRelocatingHandles.Contains(eh));
                if (!allowed)
                {
                    throw new BridgeException(
                        "INVALID_PARAMETERS",
                        $"P0.2: Handle '{eh}' in placement_guard.exclude_handles is not a verified entity actively being relocated in this transaction. Transaction aborted.",
                        handle: eh);
                }
                exclude.Add(eh);
            }
        }

        var entBounds = overrideBounds ?? ReadHandlers.TryGetBounds(placedEnt)
            ?? throw new BridgeException("INVALID_GEOMETRY", $"Placed entity '{placedEnt.Handle}' has unmeasurable GeometricExtents; transaction aborted.");

        var entSheet = WorldBoundsToSheetRect(entBounds, rotDeg);
        double usableL = zoneDto.Min.X + clearance;
        double usableB = zoneDto.Min.Y + clearance;
        double usableR = zoneDto.Max.X - clearance;
        double usableT = zoneDto.Max.Y - clearance;

        const double Tol = 1e-3;
        if (entSheet.MinX < usableL - Tol || entSheet.MaxX > usableR + Tol ||
            entSheet.MinY < usableB - Tol || entSheet.MaxY > usableT + Tol)
        {
            throw new BridgeException(
                "PLACEMENT_COLLISION",
                $"Post-layout entity '{placedEnt.Handle}' bounds [{entSheet.MinX:F1}..{entSheet.MaxX:F1}, {entSheet.MinY:F1}..{entSheet.MaxY:F1}] " +
                $"fall outside approved_zone minus clearance ({clearance:F1}): [{usableL:F1}..{usableR:F1}, {usableB:F1}..{usableT:F1}]. Transaction aborted.",
                handle: placedEnt.Handle.ToString());
        }

        // Convert approved_zone to WCS scan window (generous margin for rotated sheets)
        double pad = clearance + 100.0;
        var scanWin = Math.Abs(rotDeg) < 1e-9
            ? new BoundingBox3DDto
            {
                Min = new Point3DDto { X = zoneDto.Min.X - pad, Y = zoneDto.Min.Y - pad, Z = -1e9 },
                Max = new Point3DDto { X = zoneDto.Max.X + pad, Y = zoneDto.Max.Y + pad, Z = 1e9 }
            }
            : new BoundingBox3DDto
            {
                Min = new Point3DDto { X = entBounds.Min.X - (zoneDto.Max.X - zoneDto.Min.X) - pad, Y = entBounds.Min.Y - (zoneDto.Max.Y - zoneDto.Min.Y) - pad, Z = -1e9 },
                Max = new Point3DDto { X = entBounds.Max.X + (zoneDto.Max.X - zoneDto.Min.X) + pad, Y = entBounds.Max.Y + (zoneDto.Max.Y - zoneDto.Min.Y) + pad, Z = 1e9 }
            };

        var scan = ReadHandlers.CollectObstaclesInTransaction(db, tr, zoneDto, scanWin, exclude, ctx);
        if (!scan.Complete)
        {
            throw new BridgeException(
                "PLACEMENT_COLLISION",
                $"Obstacle scan was incomplete ({string.Join("; ", scan.Warnings)}); refusing to commit unverified placement.",
                handle: placedEnt.Handle.ToString());
        }

        foreach (var obs in scan.Obstacles)
        {
            var obS = WorldBoundsToSheetRect(obs.Bounds, rotDeg);
            bool overlaps =
                entSheet.MinX < obS.MaxX + clearance - Tol &&
                entSheet.MaxX > obS.MinX - clearance + Tol &&
                entSheet.MinY < obS.MaxY + clearance - Tol &&
                entSheet.MaxY > obS.MinY - clearance + Tol;
            if (overlaps)
            {
                throw new BridgeException(
                    "PLACEMENT_COLLISION",
                    $"Post-layout entity '{placedEnt.Handle}' [{entSheet.MinX:F1}..{entSheet.MaxX:F1}, {entSheet.MinY:F1}..{entSheet.MaxY:F1}] " +
                    $"collides with obstacle handle='{obs.Handle}' [{obS.MinX:F1}..{obS.MaxX:F1}, {obS.MinY:F1}..{obS.MaxY:F1}] " +
                    $"(type={obs.EntityType}, layer='{obs.Layer}', block='{obs.BlockName ?? "-"}') within clearance {clearance:F1}. Transaction aborted.",
                    handle: obs.Handle,
                    layer: obs.Layer);
            }
        }

        // P0.1 MLeader path obstacle verification: NEVER allow leader line to slash through DIM, TEXT, symbols, or unrelated architecture!
        if (leaderPathSegments is { Count: > 0 })
        {
            double pathPad = Math.Min(clearance * 0.25, 40.0);
            int unrelatedArchCrossings = 0;
            var unrelatedHandles = new List<string>();
            Point3d arrowOrigin = leaderPathSegments[0].A;

            foreach (var obs in scan.Obstacles)
            {
                bool hit = false;
                foreach (var seg in leaderPathSegments)
                {
                    if (SegmentIntersectsBox2D(seg.A, seg.B, obs.Bounds, pathPad))
                    {
                        hit = true;
                        break;
                    }
                }
                if (!hit) continue;

                if (IsStrictLeaderForbiddenObstacle(obs))
                {
                    throw new BridgeException(
                        "PLACEMENT_COLLISION",
                        $"P0.1 MLEADER_PATH_COLLISION: MLeader '{placedEnt.Handle}' path intersects forbidden DIM/TEXT/symbol obstacle handle='{obs.Handle}' (type={obs.EntityType}, layer='{obs.Layer}', block='{obs.BlockName ?? "-"}'). Transaction aborted.",
                        handle: obs.Handle,
                        layer: obs.Layer);
                }

                // Permit crossing ONLY the target room's immediate boundary wall handles (or entities directly bordering arrow origin)
                bool isTargetBoundary = targetRoomBoundaryHandles is not null && targetRoomBoundaryHandles.Contains(obs.Handle);
                double obsCx = 0.5 * (obs.Bounds.Min.X + obs.Bounds.Max.X);
                double obsCy = 0.5 * (obs.Bounds.Min.Y + obs.Bounds.Max.Y);
                double distFromArrow = Math.Sqrt((obsCx - arrowOrigin.X) * (obsCx - arrowOrigin.X) + (obsCy - arrowOrigin.Y) * (obsCy - arrowOrigin.Y));
                bool nearArrowWall = distFromArrow <= 1200.0;
                if (!isTargetBoundary && !nearArrowWall)
                {
                    unrelatedArchCrossings++;
                    if (unrelatedHandles.Count < 5) unrelatedHandles.Add($"{obs.Handle}({obs.EntityType}/{obs.Layer})");
                }
            }

            if (unrelatedArchCrossings > 2)
            {
                throw new BridgeException(
                    "PLACEMENT_COLLISION",
                    $"P0.1 MLEADER_PATH_COLLISION: MLeader '{placedEnt.Handle}' path slashes across {unrelatedArchCrossings} unrelated architectural elements ({string.Join(", ", unrelatedHandles)}). Choose a closer unobstructed landing pocket.",
                    handle: placedEnt.Handle.ToString());
            }
        }
    }

    private static void HandleCreateTables(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("tables", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_tables missing 'tables' array.");

        var tsDict = (DBDictionary)tr.GetObject(db.TableStyleDictionaryId, OpenMode.ForRead);

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            // P0 Guard: NEVER allow direct create_tables without a verified placement_guard!
            if (!item.TryGetProperty("placement_guard", out var guardElem) || guardElem.ValueKind != JsonValueKind.Object)
            {
                throw new BridgeException(
                    "INVALID_PARAMETERS",
                    "create_tables requires 'placement_guard' (approved_zone + positive clearance). Run plan_object_placement preview first.");
            }

            var table = new Table();
            table.SetDatabaseDefaults(db);
            ApplyTableSpecToEntity(db, tr, tsDict, table, item, isPartialUpdate: false);

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            if (layer is not null) table.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) table.ColorIndex = aci;

            ms.AppendEntity(table);
            tr.AddNewlyCreatedDBObject(table, true);
            RebuildTableGraphics(table);

            // Mandatory in-transaction post-layout collision & zone verification (aborts transaction on ANY violation!)
            EnforcePlacementGuardInTransaction(db, tr, table, guardElem, ctx);

            var h = table.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(table);
        }
    }

    private static void HandleManageLayers(
        Database db,
        Transaction tr,
        JsonElement opElem,
        List<string> createdLayers,
        List<string> modifiedLayers,
        List<string> removedLayers,
        List<LayerSnapshot> modifiedSnapshots,
        List<LayerSnapshot> removedLayerSnapshots,
        List<(ObjectId EntityId, string OldLayer)> mergedEntityLayerSnapshots,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("layers", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "manage_layers missing 'layers' array.");

        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        var ltt = (LinetypeTable)tr.GetObject(db.LinetypeTableId, OpenMode.ForRead);

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var action = (item.GetProperty("action").GetString() ?? "modify").Trim().ToLowerInvariant();
            var name = (item.GetProperty("name").GetString() ?? string.Empty).Trim();
            if (string.IsNullOrWhiteSpace(name) || name.Contains('|'))
                throw new BridgeException("XREF_READ_ONLY", $"Layer name '{name}' is invalid or Xref-dependent.", layer: name);

            if (action == "merge" || action == "purge")
            {
                if (string.Equals(name, "0", StringComparison.OrdinalIgnoreCase) ||
                    string.Equals(name, "Defpoints", StringComparison.OrdinalIgnoreCase))
                {
                    throw new BridgeException("INVALID_PARAMETERS", $"Reserved AutoCAD layer '{name}' cannot be {action}d.", layer: name);
                }
                if (!lt.Has(name))
                    throw new BridgeException("INVALID_PARAMETERS", $"Layer '{name}' does not exist.", layer: name);

                var srcLtr = (LayerTableRecord)tr.GetObject(lt[name], OpenMode.ForRead);
                if (srcLtr.IsDependent)
                    throw new BridgeException("XREF_READ_ONLY", $"Layer '{srcLtr.Name}' is Xref-dependent.", layer: srcLtr.Name);
                if (srcLtr.IsLocked)
                    throw new BridgeException("LAYER_LOCKED", $"Layer '{srcLtr.Name}' is locked and cannot be {action}d.", layer: srcLtr.Name);
                if (srcLtr.ObjectId == db.Clayer)
                    throw new BridgeException("INVALID_PARAMETERS", $"Layer '{srcLtr.Name}' is the current active layer (CLAYER) and cannot be {action}d.", layer: srcLtr.Name);

                var snap = new LayerSnapshot
                {
                    LayerId = srcLtr.ObjectId,
                    Name = srcLtr.Name,
                    ColorIndex = srcLtr.Color.ColorIndex,
                    LinetypeObjectId = srcLtr.LinetypeObjectId,
                    LineWeight = srcLtr.LineWeight,
                    IsOff = srcLtr.IsOff,
                    IsFrozen = srcLtr.IsFrozen,
                    IsLocked = srcLtr.IsLocked,
                    IsPlottable = srcLtr.IsPlottable
                };

                if (action == "merge")
                {
                    var targetName = (ReadOptionalString(item, "target_layer") ?? string.Empty).Trim();
                    if (string.IsNullOrWhiteSpace(targetName) || targetName.Contains('|'))
                        throw new BridgeException("INVALID_PARAMETERS", $"Layer merge for '{srcLtr.Name}' requires a valid non-Xref 'target_layer'.", layer: targetName);
                    if (string.Equals(srcLtr.Name, targetName, StringComparison.OrdinalIgnoreCase))
                        throw new BridgeException("INVALID_PARAMETERS", $"Merge source and target_layer cannot be the same ('{srcLtr.Name}').", layer: srcLtr.Name);
                    if (!lt.Has(targetName))
                        throw new BridgeException("INVALID_PARAMETERS", $"Target layer '{targetName}' does not exist.", layer: targetName);

                    var dstLtr = (LayerTableRecord)tr.GetObject(lt[targetName], OpenMode.ForRead);
                    if (dstLtr.IsDependent)
                        throw new BridgeException("XREF_READ_ONLY", $"Target layer '{dstLtr.Name}' is Xref-dependent.", layer: dstLtr.Name);
                    if (dstLtr.IsLocked)
                        throw new BridgeException("LAYER_LOCKED", $"Target layer '{dstLtr.Name}' is locked.", layer: dstLtr.Name);

                    var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
                    foreach (ObjectId btrId in bt)
                    {
                        if (btrId.IsErased) continue;
                        var btr = (BlockTableRecord)tr.GetObject(btrId, OpenMode.ForRead);
                        if (btr.IsFromExternalReference || btr.IsFromOverlayReference) continue;
                        foreach (ObjectId eid in btr)
                        {
                            ctx.ThrowIfCancelledOrExpired();
                            if (eid.IsErased) continue;
                            if (tr.GetObject(eid, OpenMode.ForRead, false) is not Entity ent || ent.IsErased) continue;
                            if (string.Equals(ent.Layer, srcLtr.Name, StringComparison.OrdinalIgnoreCase))
                            {
                                ent.UpgradeOpen();
                                mergedEntityLayerSnapshots.Add((ent.ObjectId, ent.Layer));
                                ent.Layer = dstLtr.Name;
                            }
                            if (ent is BlockReference br && br.AttributeCollection.Count > 0)
                            {
                                foreach (ObjectId attId in br.AttributeCollection)
                                {
                                    if (attId.IsNull || attId.IsErased) continue;
                                    if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference att &&
                                        string.Equals(att.Layer, srcLtr.Name, StringComparison.OrdinalIgnoreCase))
                                    {
                                        att.UpgradeOpen();
                                        mergedEntityLayerSnapshots.Add((att.ObjectId, att.Layer));
                                        att.Layer = dstLtr.Name;
                                    }
                                }
                            }
                        }
                    }

                    var purgeCheck = new ObjectIdCollection { srcLtr.ObjectId };
                    db.Purge(purgeCheck);
                    if (!purgeCheck.Contains(srcLtr.ObjectId))
                    {
                        throw new BridgeException(
                            "INVALID_PARAMETERS",
                            $"Layer '{srcLtr.Name}' still has non-entity references after moving entities and could not be removed.",
                            layer: srcLtr.Name);
                    }
                    srcLtr.UpgradeOpen();
                    srcLtr.Erase(true);
                    removedLayerSnapshots.Add(snap);
                    removedLayers.Add(srcLtr.Name);
                    modifiedLayers.Add(dstLtr.Name);
                    continue;
                }
                else // action == "purge"
                {
                    var purgeCheck = new ObjectIdCollection { srcLtr.ObjectId };
                    db.Purge(purgeCheck);
                    if (!purgeCheck.Contains(srcLtr.ObjectId))
                    {
                        throw new BridgeException(
                            "INVALID_PARAMETERS",
                            $"Layer '{srcLtr.Name}' is still referenced and cannot be purged. Merge or move its entities first.",
                            layer: srcLtr.Name);
                    }
                    srcLtr.UpgradeOpen();
                    srcLtr.Erase(true);
                    removedLayerSnapshots.Add(snap);
                    removedLayers.Add(srcLtr.Name);
                    continue;
                }
            }

            LayerTableRecord ltr;
            bool isNew = false;
            string? renamedTo = null;
            if (lt.Has(name))
            {
                ltr = (LayerTableRecord)tr.GetObject(lt[name], OpenMode.ForRead);
                if (ltr.IsDependent)
                    throw new BridgeException("XREF_READ_ONLY", $"Layer '{ltr.Name}' is Xref-dependent.", layer: ltr.Name);

                if (action == "rename")
                {
                    if (string.Equals(ltr.Name, "0", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(ltr.Name, "Defpoints", StringComparison.OrdinalIgnoreCase))
                    {
                        throw new BridgeException("INVALID_PARAMETERS", $"Reserved AutoCAD layer '{ltr.Name}' cannot be renamed.", layer: ltr.Name);
                    }
                    var newName = (ReadOptionalString(item, "new_name") ?? string.Empty).Trim();
                    if (string.IsNullOrWhiteSpace(newName) || newName.Contains('|') || string.Equals(newName, "0", StringComparison.OrdinalIgnoreCase))
                        throw new BridgeException("INVALID_PARAMETERS", $"Invalid target layer new_name '{newName}'.", layer: newName);
                    if (!string.Equals(ltr.Name, newName, StringComparison.OrdinalIgnoreCase) && lt.Has(newName))
                        throw new BridgeException("INVALID_PARAMETERS", $"Target layer '{newName}' already exists.", layer: newName);
                    renamedTo = newName;
                }

                modifiedSnapshots.Add(new LayerSnapshot
                {
                    LayerId = ltr.ObjectId,
                    Name = ltr.Name,
                    RenamedTo = renamedTo,
                    ColorIndex = ltr.Color.ColorIndex,
                    LinetypeObjectId = ltr.LinetypeObjectId,
                    LineWeight = ltr.LineWeight,
                    IsOff = ltr.IsOff,
                    IsFrozen = ltr.IsFrozen,
                    IsLocked = ltr.IsLocked,
                    IsPlottable = ltr.IsPlottable
                });
                ltr.UpgradeOpen();
                if (renamedTo is not null)
                {
                    ltr.Name = renamedTo;
                }
            }
            else
            {
                if (action != "create")
                    throw new BridgeException("INVALID_PARAMETERS", $"Layer '{name}' does not exist (use action='create').", layer: name);
                if (!lt.IsWriteEnabled) lt.UpgradeOpen();
                ltr = new LayerTableRecord { Name = name };
                lt.Add(ltr);
                tr.AddNewlyCreatedDBObject(ltr, true);
                isNew = true;
            }

            if (ReadOptionalInt(item, "color_index") is { } aci && aci >= 1 && aci <= 255)
                ltr.Color = AcadColor.FromColorIndex(ColorMethod.ByAci, (short)aci);
            if (ReadOptionalString(item, "linetype") is { } ltName && !string.IsNullOrWhiteSpace(ltName))
            {
                var cleanLt = ltName.Trim();
                if (!ltt.Has(cleanLt))
                    throw new BridgeException("INVALID_PARAMETERS", $"Linetype '{cleanLt}' is not loaded in the active drawing.", layer: name);
                ltr.LinetypeObjectId = ltt[cleanLt];
            }
            if (ReadOptionalInt(item, "lineweight") is { } lw)
                ltr.LineWeight = (LineWeight)lw;
            if (item.TryGetProperty("is_off", out var offP) && (offP.ValueKind == JsonValueKind.True || offP.ValueKind == JsonValueKind.False))
                ltr.IsOff = offP.GetBoolean();
            if (item.TryGetProperty("is_frozen", out var frzP) && (frzP.ValueKind == JsonValueKind.True || frzP.ValueKind == JsonValueKind.False))
            {
                if (lt[ltr.Name] != db.Clayer) ltr.IsFrozen = frzP.GetBoolean();
            }
            if (item.TryGetProperty("is_locked", out var lckP) && (lckP.ValueKind == JsonValueKind.True || lckP.ValueKind == JsonValueKind.False))
                ltr.IsLocked = lckP.GetBoolean();
            if (item.TryGetProperty("is_plottable", out var pltP) && (pltP.ValueKind == JsonValueKind.True || pltP.ValueKind == JsonValueKind.False))
                ltr.IsPlottable = pltP.GetBoolean();

            if (isNew) createdLayers.Add(ltr.Name);
            else modifiedLayers.Add(ltr.Name);
        }
    }

    private const string KtsParentIdKey = "KTS_PARENT_ID";

    public static AssignPersistentIdsResultDto AssignKtsIds(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();

        if (router.IsReadOnly)
        {
            throw new BridgeException("PERMISSION_DENIED", "AutoCAD Bridge is in read_only mode.");
        }

        var handles = new List<string>();
        bool remintDuplicates = true;
        bool auditAllModelSpace = false;

        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            if (paramsElem.TryGetProperty("handles", out var arr) && arr.ValueKind == JsonValueKind.Array)
            {
                foreach (var item in arr.EnumerateArray())
                {
                    if (item.ValueKind == JsonValueKind.String && item.GetString() is { } s)
                        handles.Add(s.Trim());
                }
            }
            if (paramsElem.TryGetProperty("remint_duplicates", out var rdProp) &&
                (rdProp.ValueKind == JsonValueKind.True || rdProp.ValueKind == JsonValueKind.False))
            {
                remintDuplicates = rdProp.GetBoolean();
            }
            if (paramsElem.TryGetProperty("audit_all_model_space", out var amProp) &&
                amProp.ValueKind == JsonValueKind.True)
            {
                auditAllModelSpace = true;
            }
        }

        if (!auditAllModelSpace && (handles.Count == 0 || handles.Count > 200))
        {
            throw new BridgeException("INVALID_PARAMETERS", "assign_kts_ids requires 1..=200 handles (or audit_all_model_space=true).");
        }

        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var assignments = new List<AssignedPersistentIdDto>();
        var duplicateGroups = new List<DuplicateKtsIdGroupDto>();
        int remintedCount = 0;

        using (doc.LockDocument())
        using (var tr = db.TransactionManager.StartTransaction())
        {
            // Phase 1: Scan ModelSpace for existing KTS_DATA_ID occurrences to detect clone duplicates
            // (e.g., created by AutoCAD COPY, COPYCLIP/PASTECLIP, ARRAY, or INSERT+EXPLODE).
            var idToEntities = new Dictionary<string, List<(long HandleVal, string HandleStr, ObjectId Id)>>(StringComparer.OrdinalIgnoreCase);
            if (remintDuplicates || auditAllModelSpace)
            {
                var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
                var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForRead);
                foreach (ObjectId oid in ms)
                {
                    if (oid.IsErased) continue;
                    if (tr.GetObject(oid, OpenMode.ForRead, false) is Entity msEnt)
                    {
                        var existingId = ReadHandlers.TryReadKtsObjectId(msEnt, tr);
                        if (existingId is not null)
                        {
                            if (!idToEntities.TryGetValue(existingId, out var list))
                            {
                                list = new List<(long, string, ObjectId)>();
                                idToEntities[existingId] = list;
                            }
                            list.Add((msEnt.Handle.Value, msEnt.Handle.ToString(), oid));
                        }
                    }
                }
            }

            // Phase 2: Remint Policy — preserve the oldest (lowest handle value) entity and remint all newer clones,
            // recording KTS_PARENT_ID for lineage tracking.
            var remintedHandleSet = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            if (remintDuplicates)
            {
                foreach (var kv in idToEntities)
                {
                    if (kv.Value.Count <= 1) continue;
                    var ordered = kv.Value.OrderBy(x => x.HandleVal).ToList();
                    var preserved = ordered[0];
                    var dupHandles = new List<string>();

                    for (int i = 1; i < ordered.Count; i++)
                    {
                        ctx.ThrowIfCancelledOrExpired();
                        var dup = ordered[i];
                        dupHandles.Add(dup.HandleStr);

                        // Skip locked/Xref entities safely during full-space audit; raise on explicitly targeted handles
                        Entity ent;
                        try
                        {
                            ent = ResolveMutableEntity(db, tr, dup.HandleStr);
                        }
                        catch (BridgeException) when (auditAllModelSpace && !handles.Contains(dup.HandleStr, StringComparer.OrdinalIgnoreCase))
                        {
                            continue;
                        }

                        var freshUuid = Guid.NewGuid().ToString("D");
                        WriteXrecordString(ent, tr, ReadHandlers.KtsDataIdKey, freshUuid);
                        WriteXrecordString(ent, tr, KtsParentIdKey, kv.Key);
                        remintedCount++;
                        remintedHandleSet.Add(dup.HandleStr);

                        assignments.Add(new AssignedPersistentIdDto
                        {
                            Handle = dup.HandleStr,
                            KtsObjectId = freshUuid,
                            PersistentId = $"kts:{freshUuid}",
                            NewlyAssigned = false,
                            RemintedFromDuplicate = true,
                            ParentKtsId = kv.Key
                        });
                    }

                    duplicateGroups.Add(new DuplicateKtsIdGroupDto
                    {
                        KtsObjectId = kv.Key,
                        PreservedHandle = preserved.HandleStr,
                        DuplicateHandles = dupHandles
                    });
                }
            }

            // Phase 3: Assign KTS_DATA_ID to explicitly requested handles (skipping already-reminted clones)
            foreach (var raw in handles)
            {
                ctx.ThrowIfCancelledOrExpired();
                if (remintedHandleSet.Contains(raw)) continue;

                var ent = ResolveMutableEntity(db, tr, raw);
                var existing = ReadHandlers.TryReadKtsObjectId(ent, tr);
                if (existing is not null)
                {
                    assignments.Add(new AssignedPersistentIdDto
                    {
                        Handle = ent.Handle.ToString(),
                        KtsObjectId = existing,
                        PersistentId = $"kts:{existing}",
                        NewlyAssigned = false,
                        RemintedFromDuplicate = false,
                        ParentKtsId = null
                    });
                    continue;
                }

                var ktsUuid = Guid.NewGuid().ToString("D");
                WriteXrecordString(ent, tr, ReadHandlers.KtsDataIdKey, ktsUuid);
                assignments.Add(new AssignedPersistentIdDto
                {
                    Handle = ent.Handle.ToString(),
                    KtsObjectId = ktsUuid,
                    PersistentId = $"kts:{ktsUuid}",
                    NewlyAssigned = true,
                    RemintedFromDuplicate = false,
                    ParentKtsId = null
                });
            }

            ctx.ThrowIfCancelledOrExpired();
            tr.Commit();
        }

        var tokenAfter = router.BumpDrawingRevision(db);
        sw.Stop();
        ctx.Timings.AutocadExecuteMs = sw.Elapsed.TotalMilliseconds;

        return new AssignPersistentIdsResultDto
        {
            DrawingTokenAfter = tokenAfter,
            Assignments = assignments,
            DuplicateGroupsFound = duplicateGroups,
            RemintedCount = remintedCount
        };
    }

    private static void WriteXrecordString(Entity ent, Transaction tr, string key, string value)
    {
        if (ent.ExtensionDictionary.IsNull)
        {
            ent.CreateExtensionDictionary();
        }
        var extDict = (DBDictionary)tr.GetObject(ent.ExtensionDictionary, OpenMode.ForWrite);
        if (extDict.Contains(key))
        {
            var recId = extDict.GetAt(key);
            var existingRec = (Xrecord)tr.GetObject(recId, OpenMode.ForWrite);
            existingRec.Data = new ResultBuffer(new TypedValue((int)DxfCode.Text, value));
        }
        else
        {
            var xrec = new Xrecord
            {
                Data = new ResultBuffer(new TypedValue((int)DxfCode.Text, value))
            };
            extDict.SetAt(key, xrec);
            tr.AddNewlyCreatedDBObject(xrec, true);
        }
    }

    private static double NormalizeAngleTau(double angle)
    {
        const double Tau = Math.PI * 2.0;
        double a = angle % Tau;
        return a < 0.0 ? a + Tau : a;
    }

    /// <summary>
    /// Ensure a mirrored planar entity (+Z or -Z source) retains a canonical +Z normal
    /// with exact WCS vertex/angle/bulge orientation after reflection across a vertical plane.
    /// Truly tilted 3D entities keep their reflected 3D normal untouched.
    /// </summary>
    private static void NormalizeMirroredPlanarEntityToPlusZ(Entity clone, Entity srcEnt)
    {
        switch (clone)
        {
            case Polyline pl when srcEnt is Polyline srcPl:
            {
                var srcKind = ReadHandlers.ClassifyOcsNormal(srcPl.Normal);
                if (srcKind is not (ReadHandlers.OcsNormalKind.PlusZ or ReadHandlers.OcsNormalKind.MinusZ))
                    return;
                if (ReadHandlers.ClassifyOcsNormal(pl.Normal) == ReadHandlers.OcsNormalKind.MinusZ)
                {
                    int n = pl.NumberOfVertices;
                    var wcsVerts = new List<(Point2d Pt, double Bulge, double Sw, double Ew)>(n);
                    double elevWcs = n > 0 ? pl.GetPoint3dAt(0).Z : -pl.Elevation;
                    for (int i = 0; i < n; i++)
                    {
                        var p3 = pl.GetPoint3dAt(i);
                        double nb = -pl.GetBulgeAt(i);
                        if (nb == 0.0) nb = 0.0;
                        wcsVerts.Add((new Point2d(p3.X, p3.Y), nb, pl.GetStartWidthAt(i), pl.GetEndWidthAt(i)));
                    }
                    bool wasClosed = pl.Closed;
                    pl.Normal = Vector3d.ZAxis;
                    pl.Elevation = elevWcs;
                    for (int i = 0; i < n; i++)
                    {
                        var v = wcsVerts[i];
                        pl.SetPointAt(i, v.Pt);
                        pl.SetBulgeAt(i, v.Bulge);
                        pl.SetStartWidthAt(i, v.Sw);
                        pl.SetEndWidthAt(i, v.Ew);
                    }
                    pl.Closed = wasClosed;
                }
                break;
            }
            case Circle c when srcEnt is Circle srcC:
            {
                var srcKind = ReadHandlers.ClassifyOcsNormal(srcC.Normal);
                if (srcKind is not (ReadHandlers.OcsNormalKind.PlusZ or ReadHandlers.OcsNormalKind.MinusZ))
                    return;
                if (ReadHandlers.ClassifyOcsNormal(c.Normal) == ReadHandlers.OcsNormalKind.MinusZ)
                {
                    var ctr = c.Center;
                    c.Normal = Vector3d.ZAxis;
                    c.Center = ctr;
                }
                break;
            }
            case Arc a when srcEnt is Arc srcA:
            {
                var srcKind = ReadHandlers.ClassifyOcsNormal(srcA.Normal);
                if (srcKind is not (ReadHandlers.OcsNormalKind.PlusZ or ReadHandlers.OcsNormalKind.MinusZ))
                    return;
                if (ReadHandlers.ClassifyOcsNormal(a.Normal) == ReadHandlers.OcsNormalKind.MinusZ)
                {
                    var ctr = a.Center;
                    double r = a.Radius;
                    double oldSa = a.StartAngle;
                    double oldEa = a.EndAngle;
                    // For normal=(0,0,-1), OCS angle t maps to WCS angle (PI - t); reversing sweep gives CCW [PI - oldEa, PI - oldSa].
                    double newSa = NormalizeAngleTau(Math.PI - oldEa);
                    double newEa = NormalizeAngleTau(Math.PI - oldSa);
                    a.Normal = Vector3d.ZAxis;
                    a.Center = ctr;
                    a.Radius = r;
                    a.StartAngle = newSa;
                    a.EndAngle = newEa;
                }
                break;
            }
            case Ellipse el when srcEnt is Ellipse srcEl:
            {
                var srcKind = ReadHandlers.ClassifyOcsNormal(srcEl.Normal);
                if (srcKind is not (ReadHandlers.OcsNormalKind.PlusZ or ReadHandlers.OcsNormalKind.MinusZ))
                    return;
                if (ReadHandlers.ClassifyOcsNormal(el.Normal) == ReadHandlers.OcsNormalKind.MinusZ)
                {
                    var ctr = el.Center;
                    var maj = el.MajorAxis;
                    double ratio = el.RadiusRatio;
                    double sp = el.StartParam;
                    double ep = el.EndParam;
                    bool isFull = Math.Abs(ep - sp) < 1e-9 || Math.Abs(Math.Abs(ep - sp) - 2.0 * Math.PI) < 1e-6;
                    if (isFull)
                    {
                        el.Set(ctr, Vector3d.ZAxis, maj, ratio, 0.0, 2.0 * Math.PI);
                    }
                    else
                    {
                        double newSp = NormalizeAngleTau(-ep);
                        double newEp = NormalizeAngleTau(-sp);
                        if (newEp <= newSp) newEp += 2.0 * Math.PI;
                        el.Set(ctr, Vector3d.ZAxis, maj, ratio, newSp, newEp);
                    }
                }
                break;
            }
        }
    }

    private static (Point2d OcsPt, double? OcsBulge) ConvertWcsVertexToPolylineOcs(
        Polyline pl,
        string handle,
        double wx,
        double wy,
        double? wBulge)
    {
        var kind = ReadHandlers.ClassifyOcsNormal(pl.Normal);
        if (kind is ReadHandlers.OcsNormalKind.Tilted or ReadHandlers.OcsNormalKind.Invalid)
        {
            throw new BridgeException(
                "INVALID_GEOMETRY",
                $"Polyline '{handle}' has tilted/non-planar OCS normal ({pl.Normal.X:F4}, {pl.Normal.Y:F4}, {pl.Normal.Z:F4}); 2D WCS vertex modification is not supported.",
                handle: handle);
        }
        if (kind == ReadHandlers.OcsNormalKind.MinusZ)
        {
            var (ax, ay, _) = ReadHandlers.ComputeOcsBasis(pl.Normal);
            double ox = wx * ax.X + wy * ax.Y;
            double oy = wx * ay.X + wy * ay.Y;
            return (new Point2d(ox, oy), wBulge.HasValue ? -wBulge.Value : null);
        }
        return (new Point2d(wx, wy), wBulge);
    }

    private static Entity CloneEntityIntoModelSpace(
        Entity srcEnt,
        BlockTableRecord ms,
        Transaction tr,
        Matrix3d transform,
        string? destLayer,
        bool preserveReadableText,
        out bool ktsIdReminted,
        bool normalizeMirroredPlanarNormal = false)
    {
        var clone = srcEnt.Clone() as Entity
            ?? throw new BridgeException("TRANSACTION_FAILED", $"Entity '{srcEnt.Handle}' does not support Clone().", handle: srcEnt.Handle.ToString());

        clone.TransformBy(transform);
        if (normalizeMirroredPlanarNormal)
            NormalizeMirroredPlanarEntityToPlusZ(clone, srcEnt);
        if (!string.IsNullOrWhiteSpace(destLayer))
            clone.Layer = destLayer;

        if (preserveReadableText && clone is DBText dbt)
        {
            dbt.IsMirroredInX = false;
            dbt.IsMirroredInY = false;
            double rot = dbt.Rotation % (2.0 * Math.PI);
            if (rot < 0) rot += 2.0 * Math.PI;
            if (rot > Math.PI * 0.5 && rot < Math.PI * 1.5)
                dbt.Rotation = (rot + Math.PI) % (2.0 * Math.PI);
            if (dbt.HorizontalMode != TextHorizontalMode.TextLeft || dbt.VerticalMode != TextVerticalMode.TextBase)
            {
                try { dbt.AdjustAlignment(srcEnt.Database); } catch { }
            }
        }

        ms.AppendEntity(clone);
        tr.AddNewlyCreatedDBObject(clone, true);

        // Preserve BlockReference attributes on cloned/mirrored blocks cleanly
        if (srcEnt is BlockReference srcBr && clone is BlockReference dstBr && srcBr.AttributeCollection.Count > 0)
        {
            foreach (ObjectId attId in srcBr.AttributeCollection)
            {
                if (attId.IsNull || attId.IsErased) continue;
                if (tr.GetObject(attId, OpenMode.ForRead, false) is not AttributeReference srcAtt) continue;
                if (srcAtt.Clone() is not AttributeReference dstAtt) continue;
                dstAtt.TransformBy(transform);
                if (!string.IsNullOrWhiteSpace(destLayer))
                    dstAtt.Layer = destLayer;
                if (preserveReadableText)
                {
                    dstAtt.IsMirroredInX = false;
                    dstAtt.IsMirroredInY = false;
                    double arot = dstAtt.Rotation % (2.0 * Math.PI);
                    if (arot < 0) arot += 2.0 * Math.PI;
                    if (arot > Math.PI * 0.5 && arot < Math.PI * 1.5)
                        dstAtt.Rotation = (arot + Math.PI) % (2.0 * Math.PI);
                }
                dstBr.AttributeCollection.AppendAttribute(dstAtt);
                tr.AddNewlyCreatedDBObject(dstAtt, true);
            }
        }

        // Prevent duplicate KTS_DATA_ID on every copied/mirrored entity!
        var existingKts = ReadHandlers.TryReadKtsObjectId(srcEnt, tr);
        if (!string.IsNullOrWhiteSpace(existingKts))
        {
            var freshUuid = Guid.NewGuid().ToString("D");
            WriteXrecordString(clone, tr, ReadHandlers.KtsDataIdKey, freshUuid);
            WriteXrecordString(clone, tr, KtsParentIdKey, existingKts);
            ktsIdReminted = true;
        }
        else
        {
            ktsIdReminted = false;
        }
        return clone;
    }

    private static void HandleCopyEntities(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        List<HandleLineageMappingDto> handleMappings,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("copies", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "copy_entities missing 'copies' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var rawHandle = item.GetProperty("handle").GetString()
                ?? throw new BridgeException("INVALID_PARAMETERS", "copy_entities item missing handle.");
            var disp = ReadPoint(item, "displacement");
            int copyCount = ReadOptionalInt(item, "copy_count") ?? 1;
            if (copyCount < 1 || copyCount > 20)
                throw new BridgeException("INVALID_PARAMETERS", $"copy_count must be 1..=20 (got {copyCount}).", handle: rawHandle);

            var srcEnt = ResolveMutableEntity(db, tr, rawHandle);
            var destLayer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "target_layer")) ?? srcEnt.Layer;

            var newHandles = new List<string>(copyCount);
            bool anyReminted = false;
            for (int step = 1; step <= copyCount; step++)
            {
                ctx.ThrowIfCancelledOrExpired();
                var mat = Matrix3d.Displacement(new Vector3d(disp.X * step, disp.Y * step, disp.Z * step));
                var clone = CloneEntityIntoModelSpace(srcEnt, ms, tr, mat, destLayer, preserveReadableText: false, out bool reminted);
                if (reminted) anyReminted = true;
                var h = clone.Handle.ToString();
                createdHandles.Add(h);
                newHandles.Add(h);
                postFingerprints[h] = ComputeEntityFingerprint(clone, tr);
            }

            handleMappings.Add(new HandleLineageMappingDto
            {
                SourceHandle = srcEnt.Handle.ToString(),
                NewHandles = newHandles,
                Operation = "copy_entities",
                KtsIdReminted = anyReminted
            });
        }
    }

    private static void HandleMirrorEntities(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        List<string> deletedHandles,
        List<HandleLineageMappingDto> handleMappings,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("mirrors", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "mirror_entities missing 'mirrors' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var rawHandle = item.GetProperty("handle").GetString()
                ?? throw new BridgeException("INVALID_PARAMETERS", "mirror_entities item missing handle.");
            var p1 = ReadPoint(item, "axis_point1");
            var p2 = ReadPoint(item, "axis_point2");
            if (p1.DistanceTo(p2) <= 1e-6)
                throw new BridgeException("INVALID_GEOMETRY", "Mirror axis points must be distinct.", handle: rawHandle);

            bool eraseSource = item.TryGetProperty("erase_source", out var es) && es.ValueKind == JsonValueKind.True;
            bool mirrtext = item.TryGetProperty("mirrtext", out var mt) && mt.ValueKind == JsonValueKind.True;

            var srcEnt = ResolveMutableEntity(db, tr, rawHandle);
            var destLayer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "target_layer")) ?? srcEnt.Layer;

            // Mirror across the vertical plane containing the 2D XY axis so planar entities retain +Z normal
            // (Matrix3d.Mirroring(Line3d) is a 180-deg 3D rotation around the line that flips Normal to -Z!).
            var axisDir2d = new Vector3d(p2.X - p1.X, p2.Y - p1.Y, 0.0);
            if (axisDir2d.Length <= 1e-6)
                throw new BridgeException("INVALID_GEOMETRY", "Mirror axis points must have distinct XY coordinates.", handle: rawHandle);
            var planeNormal = new Vector3d(-axisDir2d.Y, axisDir2d.X, 0.0).GetNormal();
            var mirrorPlane = new Plane(new Point3d(p1.X, p1.Y, 0.0), planeNormal);
            var mirrorMat = Matrix3d.Mirroring(mirrorPlane);
            var clone = CloneEntityIntoModelSpace(
                srcEnt,
                ms,
                tr,
                mirrorMat,
                destLayer,
                preserveReadableText: !mirrtext,
                out bool reminted,
                normalizeMirroredPlanarNormal: true);
            var newH = clone.Handle.ToString();
            createdHandles.Add(newH);
            postFingerprints[newH] = ComputeEntityFingerprint(clone, tr);

            if (eraseSource)
            {
                var srcH = srcEnt.Handle.ToString();
                srcEnt.Erase(true);
                deletedHandles.Add(srcH);
                postFingerprints[srcH] = "ERASED";
            }

            handleMappings.Add(new HandleLineageMappingDto
            {
                SourceHandle = srcEnt.Handle.ToString(),
                NewHandles = new List<string> { newH },
                Operation = "mirror_entities",
                KtsIdReminted = reminted
            });
        }
    }

    private const int MaxArrayCopiesPerCall = 500;

    private static Point3d GetArrayReferencePointWcs(Entity ent)
    {
        switch (ent)
        {
            case Line ln:
                return new Point3d(
                    0.5 * (ln.StartPoint.X + ln.EndPoint.X),
                    0.5 * (ln.StartPoint.Y + ln.EndPoint.Y),
                    0.5 * (ln.StartPoint.Z + ln.EndPoint.Z));
            case Circle c:
                return c.Center;
            case Arc a:
                return a.Center;
            case BlockReference br:
                return br.Position;
            case DBText dbt:
                return (dbt.HorizontalMode == TextHorizontalMode.TextLeft && dbt.VerticalMode == TextVerticalMode.TextBase)
                    ? dbt.Position
                    : dbt.AlignmentPoint;
            case MText mt:
                return mt.Location;
            case Ellipse el:
                return el.Center;
            case Polyline pl when pl.NumberOfVertices > 0:
            {
                double minX = double.PositiveInfinity, maxX = double.NegativeInfinity;
                double minY = double.PositiveInfinity, maxY = double.NegativeInfinity;
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var p3 = pl.GetPoint3dAt(i);
                    if (p3.X < minX) minX = p3.X;
                    if (p3.X > maxX) maxX = p3.X;
                    if (p3.Y < minY) minY = p3.Y;
                    if (p3.Y > maxY) maxY = p3.Y;
                }
                return new Point3d(0.5 * (minX + maxX), 0.5 * (minY + maxY), 0.0);
            }
            default:
                try
                {
                    var ext = ent.GeometricExtents;
                    return new Point3d(
                        0.5 * (ext.MinPoint.X + ext.MaxPoint.X),
                        0.5 * (ext.MinPoint.Y + ext.MaxPoint.Y),
                        0.5 * (ext.MinPoint.Z + ext.MaxPoint.Z));
                }
                catch
                {
                    return Point3d.Origin;
                }
        }
    }

    private static Point3d ComputeGroupArrayReferencePointWcs(List<Entity> entities)
    {
        if (entities.Count == 0)
            return Point3d.Origin;
        if (entities.Count == 1)
            return GetArrayReferencePointWcs(entities[0]);

        double minX = double.PositiveInfinity, maxX = double.NegativeInfinity;
        double minY = double.PositiveInfinity, maxY = double.NegativeInfinity;
        foreach (var ent in entities)
        {
            var bb = ReadHandlers.TryComputeFastBounds(ent, Matrix3d.Identity) ?? ReadHandlers.TryGetBounds(ent);
            if (bb is not null)
            {
                if (bb.Min.X < minX) minX = bb.Min.X;
                if (bb.Max.X > maxX) maxX = bb.Max.X;
                if (bb.Min.Y < minY) minY = bb.Min.Y;
                if (bb.Max.Y > maxY) maxY = bb.Max.Y;
            }
            else
            {
                var pt = GetArrayReferencePointWcs(ent);
                if (pt.X < minX) minX = pt.X;
                if (pt.X > maxX) maxX = pt.X;
                if (pt.Y < minY) minY = pt.Y;
                if (pt.Y > maxY) maxY = pt.Y;
            }
        }
        if (double.IsFinite(minX) && double.IsFinite(maxX) && double.IsFinite(minY) && double.IsFinite(maxY))
        {
            return new Point3d(0.5 * (minX + maxX), 0.5 * (minY + maxY), 0.0);
        }
        return GetArrayReferencePointWcs(entities[0]);
    }

    private static void HandleArrayEntities(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles,
        List<HandleLineageMappingDto> handleMappings,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("array", out var arrSpec) || arrSpec.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", "array_entities missing 'array' object.");

        if (!arrSpec.TryGetProperty("handles", out var handlesElem) || handlesElem.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "array_entities missing 'handles' array.");

        var rawHandles = new List<string>();
        var seenHandles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var hElem in handlesElem.EnumerateArray())
        {
            var raw = (hElem.GetString() ?? string.Empty).Trim();
            if (string.IsNullOrWhiteSpace(raw))
                throw new BridgeException("INVALID_PARAMETERS", "array_entities contains empty handle.");
            if (!seenHandles.Add(raw))
                throw new BridgeException("INVALID_PARAMETERS", $"Duplicate source handle '{raw}' in array_entities.", handle: raw);
            rawHandles.Add(raw);
        }
        if (rawHandles.Count == 0)
            throw new BridgeException("INVALID_PARAMETERS", "array_entities requires at least 1 source handle.");

        if (!arrSpec.TryGetProperty("pattern", out var patElem) || patElem.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", "array_entities missing 'pattern' object.");

        var patKind = (patElem.TryGetProperty("kind", out var kElem) ? kElem.GetString() : null)?.Trim().ToLowerInvariant();
        var explicitDestLayer = EnsureWritableLayer(db, tr, ReadOptionalString(arrSpec, "target_layer"));

        bool isRectangular;
        int rows = 1, columns = 1;
        double rowSpacing = 0.0, colSpacing = 0.0, gridAngleDeg = 0.0;
        Point3d polarCenter = Point3d.Origin;
        Point3d? polarBasePoint = null;
        int polarCount = 0;
        double polarFillAngleDeg = 360.0;
        bool polarRotateItems = true;
        long perHandleCopies;

        if (patKind == "rectangular")
        {
            isRectangular = true;
            rows = patElem.GetProperty("rows").GetInt32();
            columns = patElem.GetProperty("columns").GetInt32();
            rowSpacing = patElem.GetProperty("row_spacing").GetDouble();
            colSpacing = patElem.GetProperty("column_spacing").GetDouble();
            gridAngleDeg = patElem.TryGetProperty("grid_angle_deg", out var ga) && ga.ValueKind == JsonValueKind.Number
                ? ga.GetDouble() : 0.0;

            if (rows < 1 || columns < 1 || (long)rows * columns < 2)
                throw new BridgeException("INVALID_PARAMETERS", $"Rectangular array requires rows>=1, columns>=1, rows*columns>=2 (got {rows}x{columns}).");
            if (!double.IsFinite(rowSpacing) || !double.IsFinite(colSpacing) || !double.IsFinite(gridAngleDeg))
                throw new BridgeException("INVALID_GEOMETRY", "Rectangular array spacing and grid_angle_deg must be finite.");
            if (rows > 1 && Math.Abs(rowSpacing) < 1e-9)
                throw new BridgeException("INVALID_GEOMETRY", "row_spacing must be non-zero when rows > 1.");
            if (columns > 1 && Math.Abs(colSpacing) < 1e-9)
                throw new BridgeException("INVALID_GEOMETRY", "column_spacing must be non-zero when columns > 1.");

            perHandleCopies = (long)rows * columns - 1L;
        }
        else if (patKind == "polar")
        {
            isRectangular = false;
            polarCenter = ReadPoint(patElem, "center");
            polarCount = patElem.GetProperty("count").GetInt32();
            polarFillAngleDeg = patElem.TryGetProperty("fill_angle_deg", out var fa) && fa.ValueKind == JsonValueKind.Number
                ? fa.GetDouble() : 360.0;
            polarRotateItems = !patElem.TryGetProperty("rotate_items", out var ri) || ri.ValueKind != JsonValueKind.False;
            if (patElem.TryGetProperty("base_point", out var bpElem) && bpElem.ValueKind == JsonValueKind.Object)
            {
                polarBasePoint = ReadPointValue(bpElem);
            }

            if (polarCount < 2)
                throw new BridgeException("INVALID_PARAMETERS", $"Polar array count (including original) must be >= 2 (got {polarCount}).");
            if (!double.IsFinite(polarFillAngleDeg) || Math.Abs(polarFillAngleDeg) <= 1e-6 || Math.Abs(polarFillAngleDeg) > 360.0 + 1e-6)
                throw new BridgeException("INVALID_GEOMETRY", $"Polar array fill_angle_deg ({polarFillAngleDeg}) must be non-zero and within [-360, 360].");

            perHandleCopies = (long)polarCount - 1L;
        }
        else
        {
            throw new BridgeException("INVALID_PARAMETERS", $"Unsupported array pattern kind '{patKind}'. Expected 'rectangular' or 'polar'.");
        }

        long totalCopies = perHandleCopies * rawHandles.Count;
        if (totalCopies <= 0 || totalCopies > MaxArrayCopiesPerCall)
        {
            throw new BridgeException(
                "INVALID_PARAMETERS",
                $"array_entities would create {totalCopies} copies, exceeding the hard limit of {MaxArrayCopiesPerCall} copies per call (requests are never truncated).");
        }

        // Pre-validate all source entities belong to ModelSpace and are writable/non-Xref before creating any clone
        var srcEntities = new List<Entity>(rawHandles.Count);
        foreach (var rawH in rawHandles)
        {
            ctx.ThrowIfCancelledOrExpired();
            var srcEnt = ResolveMutableEntity(db, tr, rawH);
            if (srcEnt.OwnerId != ms.ObjectId)
            {
                throw new BridgeException(
                    "UNSUPPORTED_SPACE",
                    $"Entity '{rawH}' is not in ModelSpace (PaperSpace/nested entities are out of scope).",
                    handle: rawH);
            }
            srcEntities.Add(srcEnt);
        }

        // Pre-compute rectangular displacements (row-major, skipping (0,0)) or polar step angles
        List<Matrix3d>? rectMatrices = null;
        List<double>? polarStepAnglesRad = null;
        if (isRectangular)
        {
            rectMatrices = new List<Matrix3d>((int)perHandleCopies);
            double rad = gridAngleDeg * Math.PI / 180.0;
            double cosA = Math.Cos(rad);
            double sinA = Math.Sin(rad);
            for (int r = 0; r < rows; r++)
            {
                for (int c = 0; c < columns; c++)
                {
                    if (r == 0 && c == 0) continue;
                    double lx = c * colSpacing;
                    double ly = r * rowSpacing;
                    double dx = lx * cosA - ly * sinA;
                    double dy = lx * sinA + ly * cosA;
                    rectMatrices.Add(Matrix3d.Displacement(new Vector3d(dx, dy, 0.0)));
                }
            }
        }
        else
        {
            polarStepAnglesRad = new List<double>((int)perHandleCopies);
            bool isFullCircle = Math.Abs(Math.Abs(polarFillAngleDeg) - 360.0) <= 1e-6;
            double denom = isFullCircle ? polarCount : (polarCount - 1);
            double stepDeg = polarFillAngleDeg / denom;
            for (int k = 1; k < polarCount; k++)
            {
                polarStepAnglesRad.Add((stepDeg * k) * Math.PI / 180.0);
            }
        }

        // For polar arrays with rotate_items=false, compute ONE shared reference point for the entire group
        // (explicit base_point if supplied, otherwise single-entity ref or combined WCS XY bounds center)
        // so multi-entity groups (e.g. table + chairs) stay rigidly aligned without drifting apart.
        Point3d sharedPolarGroupRef = Point3d.Origin;
        if (!isRectangular && !polarRotateItems)
        {
            sharedPolarGroupRef = polarBasePoint ?? ComputeGroupArrayReferencePointWcs(srcEntities);
        }

        foreach (var srcEnt in srcEntities)
        {
            ctx.ThrowIfCancelledOrExpired();
            var newHandles = new List<string>((int)perHandleCopies);
            bool anyReminted = false;

            if (isRectangular)
            {
                foreach (var mat in rectMatrices!)
                {
                    ctx.ThrowIfCancelledOrExpired();
                    var clone = CloneEntityIntoModelSpace(srcEnt, ms, tr, mat, explicitDestLayer, preserveReadableText: false, out bool reminted);
                    if (reminted) anyReminted = true;
                    var h = clone.Handle.ToString();
                    createdHandles.Add(h);
                    newHandles.Add(h);
                    postFingerprints[h] = ComputeEntityFingerprint(clone, tr);
                }
            }
            else
            {
                foreach (var angleRad in polarStepAnglesRad!)
                {
                    ctx.ThrowIfCancelledOrExpired();
                    Matrix3d mat;
                    if (polarRotateItems)
                    {
                        mat = Matrix3d.Rotation(angleRad, Vector3d.ZAxis, polarCenter);
                    }
                    else
                    {
                        var rotPt = sharedPolarGroupRef.TransformBy(Matrix3d.Rotation(angleRad, Vector3d.ZAxis, polarCenter));
                        mat = Matrix3d.Displacement(new Vector3d(rotPt.X - sharedPolarGroupRef.X, rotPt.Y - sharedPolarGroupRef.Y, 0.0));
                    }
                    var clone = CloneEntityIntoModelSpace(srcEnt, ms, tr, mat, explicitDestLayer, preserveReadableText: false, out bool reminted);
                    if (reminted) anyReminted = true;
                    var h = clone.Handle.ToString();
                    createdHandles.Add(h);
                    newHandles.Add(h);
                    postFingerprints[h] = ComputeEntityFingerprint(clone, tr);
                }
            }

            handleMappings.Add(new HandleLineageMappingDto
            {
                SourceHandle = srcEnt.Handle.ToString(),
                NewHandles = newHandles,
                Operation = "array_entities",
                KtsIdReminted = anyReminted
            });
        }
    }

    private static void HandleModifyEntities(
        Database db,
        Transaction tr,
        JsonElement opElem,
        List<string> modifiedHandles,
        List<EntitySnapshot> snapshots,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("modifications", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "modify_entities missing 'modifications' array.");

        // P0.2: Collect verified relocating handles from this batch (only entities actually targeted by this modify_entities batch may be excluded)
        var verifiedBatchHandles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var preItem in arr.EnumerateArray())
        {
            if (preItem.TryGetProperty("handle", out var hPre) && hPre.ValueKind == JsonValueKind.String && !string.IsNullOrWhiteSpace(hPre.GetString()))
            {
                var hClean = hPre.GetString()!.Trim();
                bool isMovingOrResizing =
                    (preItem.TryGetProperty("translate", out var tp) && tp.ValueKind == JsonValueKind.Object) ||
                    (preItem.TryGetProperty("rotate_z_deg", out var rp) && rp.ValueKind == JsonValueKind.Number) ||
                    (preItem.TryGetProperty("scale_factor", out var sp) && sp.ValueKind == JsonValueKind.Number) ||
                    (preItem.TryGetProperty("table_update", out var up) && up.ValueKind == JsonValueKind.Object);
                if (isMovingOrResizing)
                    verifiedBatchHandles.Add(hClean);
            }
        }

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var rawHandle = item.GetProperty("handle").GetString()
                ?? throw new BridgeException("INVALID_PARAMETERS", "Modification missing handle.");

            var ent = ResolveMutableEntity(db, tr, rawHandle);

            bool hasTranslate = item.TryGetProperty("translate", out var tElemCheck) && tElemCheck.ValueKind == JsonValueKind.Object;
            bool hasRotate = item.TryGetProperty("rotate_z_deg", out var rPropCheck) && rPropCheck.ValueKind == JsonValueKind.Number;
            bool hasScale = item.TryGetProperty("scale_factor", out var sPropCheck) && sPropCheck.ValueKind == JsonValueKind.Number;
            bool hasTableUpdate = item.TryGetProperty("table_update", out var tblUpdCheck) && tblUpdCheck.ValueKind == JsonValueKind.Object;
            bool hasPlacementGuard = item.TryGetProperty("placement_guard", out var modGuard) && modGuard.ValueKind == JsonValueKind.Object;

            // P0.1: Moving, resizing, rotating, or updating content of an AcDbTable can change its bounding box -> placement_guard is MANDATORY!
            if (ent is Table && (hasTranslate || hasRotate || hasScale || hasTableUpdate) && !hasPlacementGuard)
            {
                throw new BridgeException(
                    "INVALID_PARAMETERS",
                    $"P0.1: Modifying table '{rawHandle}' (move/resize/rotate/table_update) can change its bounds and requires a verified 'placement_guard'. Run plan_object_placement preview first.",
                    handle: rawHandle);
            }

            snapshots.Add(CaptureEntitySnapshot(ent, tr));

            var targetLayer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            if (targetLayer is not null) ent.Layer = targetLayer;
            if (ReadOptionalInt(item, "color_index") is { } aci) ent.ColorIndex = aci;

            var pivot = item.TryGetProperty("pivot", out var pElem) && pElem.ValueKind == JsonValueKind.Object
                ? ReadPointValue(pElem)
                : Point3d.Origin;

            if (item.TryGetProperty("scale_factor", out var sProp) && sProp.ValueKind == JsonValueKind.Number)
            {
                ent.TransformBy(Matrix3d.Scaling(sProp.GetDouble(), pivot));
            }

            if (item.TryGetProperty("rotate_z_deg", out var rProp) && rProp.ValueKind == JsonValueKind.Number)
            {
                double rad = rProp.GetDouble() * Math.PI / 180.0;
                ent.TransformBy(Matrix3d.Rotation(rad, Vector3d.ZAxis, pivot));
            }

            if (item.TryGetProperty("translate", out var tElem) && tElem.ValueKind == JsonValueKind.Object)
            {
                var delta = ReadPointValue(tElem);
                ent.TransformBy(Matrix3d.Displacement(new Vector3d(delta.X, delta.Y, delta.Z)));
            }

            if (item.TryGetProperty("radius", out var radProp) && radProp.ValueKind == JsonValueKind.Number && ent is Circle c)
            {
                c.Radius = radProp.GetDouble();
            }

            if (item.TryGetProperty("set_start_point", out var spProp) && spProp.ValueKind == JsonValueKind.Object)
            {
                if (ent is not Line modLine)
                    throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawHandle}' is not a Line (set_start_point requires LINE).", handle: rawHandle);
                modLine.StartPoint = ReadPointValue(spProp);
            }
            if (item.TryGetProperty("set_end_point", out var epProp) && epProp.ValueKind == JsonValueKind.Object)
            {
                if (ent is not Line modLine)
                    throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawHandle}' is not a Line (set_end_point requires LINE).", handle: rawHandle);
                modLine.EndPoint = ReadPointValue(epProp);
            }

            if (item.TryGetProperty("set_vertices", out var setVertsProp) && setVertsProp.ValueKind == JsonValueKind.Array)
            {
                if (ent is not Polyline vertPl)
                    throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawHandle}' is not a Polyline (set_vertices requires LWPOLYLINE).", handle: rawHandle);
                var newVerts = new List<(Point2d Pt, double Bulge, double Sw, double Ew)>();
                foreach (var v in setVertsProp.EnumerateArray())
                {
                    double vx = v.GetProperty("x").GetDouble();
                    double vy = v.GetProperty("y").GetDouble();
                    double vb = v.TryGetProperty("bulge", out var bp) && bp.ValueKind == JsonValueKind.Number ? bp.GetDouble() : 0.0;
                    double sw = v.TryGetProperty("start_width", out var swp) && swp.ValueKind == JsonValueKind.Number ? swp.GetDouble() : 0.0;
                    double ew = v.TryGetProperty("end_width", out var ewp) && ewp.ValueKind == JsonValueKind.Number ? ewp.GetDouble() : 0.0;
                    var (ocsPt, ocsBulge) = ConvertWcsVertexToPolylineOcs(vertPl, rawHandle, vx, vy, vb);
                    newVerts.Add((ocsPt, ocsBulge ?? 0.0, sw, ew));
                }
                if (newVerts.Count < 2)
                    throw new BridgeException("INVALID_GEOMETRY", "set_vertices requires at least 2 vertices.", handle: rawHandle);

                // In-place vertex replacement: preserves Handle, XDATA, ExtensionDictionary (KTS_DATA_ID), Layer, Elevation!
                while (vertPl.NumberOfVertices > 1)
                    vertPl.RemoveVertexAt(vertPl.NumberOfVertices - 1);
                for (int i = 0; i < newVerts.Count; i++)
                {
                    var nv = newVerts[i];
                    if (i == 0 && vertPl.NumberOfVertices == 1)
                    {
                        vertPl.SetPointAt(0, nv.Pt);
                        vertPl.SetBulgeAt(0, nv.Bulge);
                        vertPl.SetStartWidthAt(0, nv.Sw);
                        vertPl.SetEndWidthAt(0, nv.Ew);
                    }
                    else
                    {
                        vertPl.AddVertexAt(i, nv.Pt, nv.Bulge, nv.Sw, nv.Ew);
                    }
                }
            }
            else if (item.TryGetProperty("move_vertices", out var moveVertsProp) && moveVertsProp.ValueKind == JsonValueKind.Array)
            {
                if (ent is not Polyline vertPl)
                    throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawHandle}' is not a Polyline (move_vertices requires LWPOLYLINE).", handle: rawHandle);
                foreach (var mv in moveVertsProp.EnumerateArray())
                {
                    int vIdx = mv.GetProperty("index").GetInt32();
                    if (vIdx < 0 || vIdx >= vertPl.NumberOfVertices)
                        throw new BridgeException("INVALID_PARAMETERS", $"Vertex index {vIdx} out of range (0..{vertPl.NumberOfVertices - 1}) on Polyline '{rawHandle}'.", handle: rawHandle);
                    double vx = mv.GetProperty("x").GetDouble();
                    double vy = mv.GetProperty("y").GetDouble();
                    double? vb = mv.TryGetProperty("bulge", out var bp) && bp.ValueKind == JsonValueKind.Number ? bp.GetDouble() : null;
                    var (ocsPt, ocsBulge) = ConvertWcsVertexToPolylineOcs(vertPl, rawHandle, vx, vy, vb);
                    vertPl.SetPointAt(vIdx, ocsPt);
                    if (ocsBulge.HasValue)
                        vertPl.SetBulgeAt(vIdx, ocsBulge.Value);
                }
            }

            if (item.TryGetProperty("closed", out var clProp) &&
                (clProp.ValueKind == JsonValueKind.True || clProp.ValueKind == JsonValueKind.False) &&
                ent is Polyline modPl)
            {
                modPl.Closed = clProp.GetBoolean();
            }

            if (item.TryGetProperty("text_content", out var txtProp) && txtProp.ValueKind == JsonValueKind.String)
            {
                var newText = txtProp.GetString() ?? string.Empty;
                if (ent is DBText dbt)
                {
                    dbt.TextString = newText;
                    if (dbt.HorizontalMode != TextHorizontalMode.TextLeft || dbt.VerticalMode != TextVerticalMode.TextBase)
                    {
                        try { dbt.AdjustAlignment(db); } catch { }
                    }
                }
                else if (ent is MText mtxt) mtxt.Contents = newText;
            }

            if (item.TryGetProperty("attributes", out var attrsProp) && attrsProp.ValueKind == JsonValueKind.Object)
            {
                if (ent is not BlockReference attrBr)
                    throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawHandle}' is not a BlockReference (attributes requires BlockReference).", handle: rawHandle);

                var requested = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (var prop in attrsProp.EnumerateObject())
                {
                    if (prop.Value.ValueKind == JsonValueKind.String)
                    {
                        requested[prop.Name.Trim()] = prop.Value.GetString() ?? string.Empty;
                    }
                    else
                    {
                        throw new BridgeException("INVALID_PARAMETERS", $"Attribute '{prop.Name}' on BlockReference '{rawHandle}' must be a string.", handle: rawHandle);
                    }
                }
                if (requested.Count == 0)
                    throw new BridgeException("INVALID_PARAMETERS", $"BlockReference '{rawHandle}' received empty 'attributes' map.", handle: rawHandle);

                var matchedTags = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                var availableTags = new List<string>();
                var ltCheck = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
                foreach (ObjectId attId in attrBr.AttributeCollection)
                {
                    if (attId.IsNull || attId.IsErased) continue;
                    if (tr.GetObject(attId, OpenMode.ForRead, false) is not AttributeReference attRef) continue;
                    var tag = attRef.Tag ?? string.Empty;
                    availableTags.Add(tag);
                    if (requested.TryGetValue(tag, out var newAttrVal))
                    {
                        if (ltCheck.Has(attRef.Layer))
                        {
                            var attLtr = (LayerTableRecord)tr.GetObject(ltCheck[attRef.Layer], OpenMode.ForRead);
                            if (attLtr.IsLocked)
                                throw new BridgeException("LAYER_LOCKED", $"Attribute '{tag}' on '{rawHandle}' is on locked layer '{attRef.Layer}'.", handle: rawHandle, layer: attRef.Layer);
                        }
                        attRef.UpgradeOpen();
                        attRef.TextString = newAttrVal;
                        if (attRef.IsMTextAttribute)
                        {
                            try { attRef.UpdateMTextAttribute(); } catch { }
                        }
                        if (attRef.HorizontalMode != TextHorizontalMode.TextLeft || attRef.VerticalMode != TextVerticalMode.TextBase)
                        {
                            try { attRef.AdjustAlignment(db); } catch { }
                        }
                        matchedTags.Add(tag);
                    }
                }
                var missingTags = requested.Keys.Where(k => !matchedTags.Contains(k)).ToList();
                if (missingTags.Count > 0)
                {
                    throw new BridgeException(
                        "INVALID_PARAMETERS",
                        $"BlockReference '{rawHandle}' missing attribute tag(s): {string.Join(", ", missingTags)} (available: {string.Join(", ", availableTags)}).",
                        handle: rawHandle);
                }
            }

            if (item.TryGetProperty("table_update", out var tblUpdProp) && tblUpdProp.ValueKind == JsonValueKind.Object)
            {
                if (ent is not Table modTable)
                    throw new BridgeException("INVALID_PARAMETERS", $"Handle '{rawHandle}' is not an AcDbTable (table_update requires Table).", handle: rawHandle);
                var tsDict = (DBDictionary)tr.GetObject(db.TableStyleDictionaryId, OpenMode.ForRead);
                ApplyTableSpecToEntity(db, tr, tsDict, modTable, tblUpdProp, isPartialUpdate: true);
                RebuildTableGraphics(modTable);
            }
            else if (ent is Table movedTable)
            {
                RebuildTableGraphics(movedTable);
            }

            if (hasPlacementGuard)
            {
                EnforcePlacementGuardInTransaction(db, tr, ent, modGuard, ctx, verifiedBatchHandles);
            }

            var h = ent.Handle.ToString();
            modifiedHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(ent, tr);
        }
    }

    private static void HandleDeleteEntities(
        Database db,
        Transaction tr,
        JsonElement opElem,
        List<string> deletedHandles,
        Dictionary<string, string> postFingerprints,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("handles", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "delete_entities missing 'handles' array.");

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var rawHandle = item.GetString()
                ?? throw new BridgeException("INVALID_PARAMETERS", "Delete handle must be a string.");
            var ent = ResolveMutableEntity(db, tr, rawHandle);
            var h = ent.Handle.ToString();
            ent.Erase(true);
            deletedHandles.Add(h);
            postFingerprints[h] = "ERASED";
        }
    }

    private static Entity ResolveMutableEntity(Database db, Transaction tr, string rawHandle)
    {
        if (!ReadHandlers.TryParseHandle(rawHandle, out var handleVal) ||
            !db.TryGetObjectId(handleVal, out var objId) ||
            objId.IsNull ||
            objId.IsErased)
        {
            throw new BridgeException("HANDLE_NOT_FOUND", $"Entity handle '{rawHandle}' was not found.", handle: rawHandle);
        }

        if (tr.GetObject(objId, OpenMode.ForRead, false) is not Entity readEnt || readEnt.IsErased)
        {
            throw new BridgeException("HANDLE_NOT_FOUND", $"Handle '{rawHandle}' is not an active Entity.", handle: rawHandle);
        }

        // Guard 1: External Reference protection
        if (readEnt.Database != db || readEnt.Layer.Contains('|'))
        {
            throw new BridgeException(
                "XREF_READ_ONLY",
                $"Entity '{rawHandle}' belongs to an Xref and cannot be modified or deleted.",
                handle: rawHandle,
                layer: readEnt.Layer);
        }

        if (readEnt is BlockReference br && br.BlockTableRecord.IsValid)
        {
            if (tr.GetObject(br.BlockTableRecord, OpenMode.ForRead) is BlockTableRecord btr && btr.IsFromExternalReference)
            {
                throw new BridgeException(
                    "XREF_READ_ONLY",
                    $"Entity '{rawHandle}' is an Xref reference and cannot be modified directly.",
                    handle: rawHandle,
                    layer: readEnt.Layer);
            }
        }

        // Guard 2: Locked layer protection (never silently unlock!)
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        if (lt.Has(readEnt.Layer))
        {
            var ltr = (LayerTableRecord)tr.GetObject(lt[readEnt.Layer], OpenMode.ForRead);
            if (ltr.IsLocked)
            {
                throw new BridgeException(
                    "LAYER_LOCKED",
                    $"Entity '{rawHandle}' is on locked layer '{readEnt.Layer}'.",
                    handle: rawHandle,
                    layer: readEnt.Layer);
            }
        }

        readEnt.UpgradeOpen();
        return readEnt;
    }

    private static string? EnsureWritableLayer(Database db, Transaction tr, string? layerName)
    {
        if (string.IsNullOrWhiteSpace(layerName)) return null;
        var clean = layerName.Trim();
        if (clean.Contains('|'))
        {
            throw new BridgeException("XREF_READ_ONLY", $"Cannot write to Xref layer '{clean}'.", layer: clean);
        }

        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        if (lt.Has(clean))
        {
            var ltr = (LayerTableRecord)tr.GetObject(lt[clean], OpenMode.ForRead);
            if (ltr.IsLocked)
            {
                throw new BridgeException("LAYER_LOCKED", $"Target layer '{clean}' is locked.", layer: clean);
            }
            if (ltr.IsDependent)
            {
                throw new BridgeException("XREF_READ_ONLY", $"Target layer '{clean}' is Xref-dependent.", layer: clean);
            }
            return ltr.Name;
        }

        lt.UpgradeOpen();
        var created = new LayerTableRecord { Name = clean };
        lt.Add(created);
        tr.AddNewlyCreatedDBObject(created, true);
        return clean;
    }

    private static EntitySnapshot CaptureEntitySnapshot(Entity ent, Transaction tr)
    {
        return ent switch
        {
            Line line => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "line",
                LineStart = line.StartPoint,
                LineEnd = line.EndPoint
            },
            Circle circle => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "circle",
                CircleCenter = circle.Center,
                CircleRadius = circle.Radius
            },
            Polyline pl => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "polyline",
                PolylineClosed = pl.Closed,
                PolylineElevation = pl.Elevation,
                PolylineNormal = pl.Normal,
                PolylineVertices = Enumerable.Range(0, pl.NumberOfVertices)
                    .Select(i => (pl.GetPoint2dAt(i), pl.GetBulgeAt(i), pl.GetStartWidthAt(i), pl.GetEndWidthAt(i)))
                    .ToList()
            },
            DBText dbt => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "text",
                TextContent = dbt.TextString,
                EntityPosition = dbt.Position
            },
            MText mtxt => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "m_text",
                TextContent = mtxt.Contents,
                EntityPosition = mtxt.Location
            },
            Table tb => CaptureTableSnapshot(tb),
            BlockReference br => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "block_reference",
                EntityPosition = br.Position,
                BlockAttributes = CaptureBlockAttributes(br, tr)
            },
            _ => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "generic"
            }
        };
    }

    private static EntitySnapshot CaptureTableSnapshot(Table tb)
    {
        int nr = tb.Rows.Count;
        int nc = tb.Columns.Count;
        var rowHeights = new List<double>(nr);
        for (int r = 0; r < nr; r++) rowHeights.Add(tb.Rows[r].Height);
        var colWidths = new List<double>(nc);
        for (int c = 0; c < nc; c++) colWidths.Add(tb.Columns[c].Width);

        bool titleMerged = false;
        try { titleMerged = nr > 0 && nc > 1 && tb.Cells[0, 0].IsMerged == true; } catch { }

        var cells = new List<List<TableCellSnapshot>>(nr);
        for (int r = 0; r < nr; r++)
        {
            var rowList = new List<TableCellSnapshot>(nc);
            for (int c = 0; c < nc; c++)
            {
                string txt = string.Empty;
                double? th = null;
                CellAlignment? al = null;
                try { txt = tb.Cells[r, c].TextString ?? string.Empty; } catch { }
                try { th = tb.Cells[r, c].TextHeight; } catch { }
                try { al = tb.Cells[r, c].Alignment; } catch { }
                rowList.Add(new TableCellSnapshot { Text = txt, TextHeight = th, Alignment = al });
            }
            cells.Add(rowList);
        }

        double? origHCellMargin = null;
        double? origVCellMargin = null;
        if (nr > 0 && nc > 0)
        {
            try
            {
                origHCellMargin = tb.Cells[0, 0].Borders.Horizontal.Margin;
                origVCellMargin = tb.Cells[0, 0].Borders.Vertical.Margin;
            }
            catch { }
        }

        return new EntitySnapshot
        {
            Handle = tb.Handle.ToString(),
            Layer = tb.Layer,
            ColorIndex = tb.ColorIndex,
            Kind = "table",
            TablePosition = tb.Position,
            TableStyleId = tb.TableStyle,
            TableNumRows = nr,
            TableNumCols = nc,
            TableTitleMerged = titleMerged,
            TableRowHeights = rowHeights,
            TableColWidths = colWidths,
            TableHorzCellMargin = origHCellMargin,
            TableVertCellMargin = origVCellMargin,
            TableCells = cells
        };
    }

    private static List<(ObjectId AttrId, string Tag, string TextString)>? CaptureBlockAttributes(BlockReference br, Transaction tr)
    {
        if (br.AttributeCollection.Count == 0) return null;
        var list = new List<(ObjectId, string, string)>(br.AttributeCollection.Count);
        foreach (ObjectId attId in br.AttributeCollection)
        {
            if (attId.IsNull || attId.IsErased) continue;
            if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference attRef)
            {
                list.Add((attId, attRef.Tag ?? string.Empty, attRef.TextString ?? string.Empty));
            }
        }
        return list.Count > 0 ? list : null;
    }

    private static void RestoreEntitySnapshot(Entity ent, EntitySnapshot snap, Transaction tr)
    {
        ent.Layer = snap.Layer;
        ent.ColorIndex = snap.ColorIndex;

        switch (ent)
        {
            case Line line when snap.LineStart.HasValue && snap.LineEnd.HasValue:
                line.StartPoint = snap.LineStart.Value;
                line.EndPoint = snap.LineEnd.Value;
                break;
            case Circle circle when snap.CircleCenter.HasValue && snap.CircleRadius.HasValue:
                circle.Center = snap.CircleCenter.Value;
                circle.Radius = snap.CircleRadius.Value;
                break;
            case Polyline pl when snap.PolylineVertices is not null:
                if (snap.PolylineNormal.HasValue)
                    pl.Normal = snap.PolylineNormal.Value;
                while (pl.NumberOfVertices > 1)
                {
                    pl.RemoveVertexAt(pl.NumberOfVertices - 1);
                }
                for (int i = 0; i < snap.PolylineVertices.Count; i++)
                {
                    var v = snap.PolylineVertices[i];
                    if (i == 0 && pl.NumberOfVertices == 1)
                    {
                        pl.SetPointAt(0, v.Pt);
                        pl.SetBulgeAt(0, v.Bulge);
                        pl.SetStartWidthAt(0, v.StartWidth);
                        pl.SetEndWidthAt(0, v.EndWidth);
                    }
                    else
                    {
                        pl.AddVertexAt(i, v.Pt, v.Bulge, v.StartWidth, v.EndWidth);
                    }
                }
                pl.Closed = snap.PolylineClosed;
                pl.Elevation = snap.PolylineElevation;
                break;
            case DBText dbt:
                if (snap.EntityPosition.HasValue) dbt.Position = snap.EntityPosition.Value;
                if (snap.TextContent is not null) dbt.TextString = snap.TextContent;
                if (dbt.HorizontalMode != TextHorizontalMode.TextLeft || dbt.VerticalMode != TextVerticalMode.TextBase)
                {
                    try { dbt.AdjustAlignment(dbt.Database); } catch { }
                }
                break;
            case MText mtxt:
                if (snap.EntityPosition.HasValue) mtxt.Location = snap.EntityPosition.Value;
                if (snap.TextContent is not null) mtxt.Contents = snap.TextContent;
                break;
            case Table tb when snap.TablePosition.HasValue:
                try { tb.SuppressRegenerateTable(true); } catch { }
                try
                {
                    if (snap.TableStyleId.HasValue && !snap.TableStyleId.Value.IsNull && !snap.TableStyleId.Value.IsErased)
                        tb.TableStyle = snap.TableStyleId.Value;
                    if (snap.TableHorzCellMargin.HasValue || snap.TableVertCellMargin.HasValue)
                    {
                        try
                        {
                            for (int r = 0; r < tb.Rows.Count; r++)
                            {
                                for (int c = 0; c < tb.Columns.Count; c++)
                                {
                                    if (snap.TableHorzCellMargin.HasValue)
                                        tb.Cells[r, c].Borders.Horizontal.Margin = snap.TableHorzCellMargin.Value;
                                    if (snap.TableVertCellMargin.HasValue)
                                        tb.Cells[r, c].Borders.Vertical.Margin = snap.TableVertCellMargin.Value;
                                }
                            }
                        }
                        catch { }
                    }
                    if (snap.TableNumRows > 0 && snap.TableNumCols > 0)
                    {
                        if (tb.Rows.Count > 0 && tb.Columns.Count > 1)
                        {
                            try { tb.UnmergeCells(CellRange.Create(tb, 0, 0, 0, tb.Columns.Count - 1)); } catch { }
                        }
                        if (tb.Rows.Count != snap.TableNumRows || tb.Columns.Count != snap.TableNumCols)
                        {
                            tb.SetSize(snap.TableNumRows, snap.TableNumCols);
                        }
                        if (snap.TableTitleMerged && snap.TableNumCols > 1)
                        {
                            try { tb.MergeCells(CellRange.Create(tb, 0, 0, 0, snap.TableNumCols - 1)); } catch { }
                        }
                        if (snap.TableColWidths is not null)
                        {
                            for (int c = 0; c < Math.Min(snap.TableColWidths.Count, tb.Columns.Count); c++)
                                tb.Columns[c].Width = snap.TableColWidths[c];
                        }
                        if (snap.TableCells is not null)
                        {
                            for (int r = 0; r < Math.Min(snap.TableCells.Count, tb.Rows.Count); r++)
                            {
                                for (int c = 0; c < Math.Min(snap.TableCells[r].Count, tb.Columns.Count); c++)
                                {
                                    if (r == 0 && c > 0 && snap.TableTitleMerged) continue;
                                    var cellSnap = snap.TableCells[r][c];
                                    tb.Cells[r, c].TextString = cellSnap.Text;
                                    if (cellSnap.TextHeight.HasValue && cellSnap.TextHeight.Value > 1e-4)
                                        tb.Cells[r, c].TextHeight = cellSnap.TextHeight.Value;
                                    if (cellSnap.Alignment.HasValue)
                                        tb.Cells[r, c].Alignment = cellSnap.Alignment.Value;
                                }
                            }
                        }
                        if (snap.TableRowHeights is not null)
                        {
                            for (int r = 0; r < Math.Min(snap.TableRowHeights.Count, tb.Rows.Count); r++)
                                tb.Rows[r].Height = snap.TableRowHeights[r];
                        }
                    }
                    tb.Position = snap.TablePosition.Value;
                }
                finally
                {
                    try { tb.SuppressRegenerateTable(false); } catch { }
                }
                RebuildTableGraphics(tb);
                break;
            case BlockReference br:
                if (snap.EntityPosition.HasValue) br.Position = snap.EntityPosition.Value;
                if (snap.BlockAttributes is not null)
                {
                    foreach (var (attId, _, oldText) in snap.BlockAttributes)
                    {
                        if (attId.IsNull || attId.IsErased) continue;
                        if (tr.GetObject(attId, OpenMode.ForWrite, false) is AttributeReference attRef)
                        {
                            attRef.TextString = oldText;
                            if (attRef.IsMTextAttribute)
                            {
                                try { attRef.UpdateMTextAttribute(); } catch { }
                            }
                            if (attRef.HorizontalMode != TextHorizontalMode.TextLeft || attRef.VerticalMode != TextVerticalMode.TextBase)
                            {
                                try { attRef.AdjustAlignment(br.Database); } catch { }
                            }
                        }
                    }
                }
                break;
        }
    }

    public static SaveDrawingResultDto SaveDrawing(DocumentRouter router, JsonElement paramsElem, RequestExecutionContext ctx)
    {
        if (router.IsReadOnly)
        {
            throw new BridgeException("PERMISSION_DENIED", "AutoCAD Bridge is running in read_only mode.");
        }

        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;

        string? saveAsPath = null;
        bool confirmOverwrite = false;
        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            saveAsPath = ReadOptionalString(paramsElem, "save_as_path");
            if (paramsElem.TryGetProperty("confirm_overwrite_source", out var ov) && ov.ValueKind == JsonValueKind.True)
            {
                confirmOverwrite = true;
            }
        }

        string currentPath = File.Exists(doc.Name) ? Path.GetFullPath(doc.Name) : string.Empty;
        string targetPath;
        bool savedAsCopy;

        if (!string.IsNullOrWhiteSpace(saveAsPath))
        {
            targetPath = Path.GetFullPath(saveAsPath.Trim());
            if (!targetPath.EndsWith(".dwg", StringComparison.OrdinalIgnoreCase))
            {
                throw new BridgeException("INVALID_PARAMETERS", "save_as_path must end with .dwg.");
            }
            var parentDir = Path.GetDirectoryName(targetPath);
            if (!string.IsNullOrEmpty(parentDir) && !Directory.Exists(parentDir))
            {
                Directory.CreateDirectory(parentDir);
            }
            bool sameAsOpen = !string.IsNullOrEmpty(currentPath) &&
                              string.Equals(targetPath, currentPath, StringComparison.OrdinalIgnoreCase);
            if (sameAsOpen)
            {
                throw new BridgeException(
                    "INVALID_PARAMETERS",
                    "save_as_path matches the currently open drawing path (AutoCAD locks open DWG handles during SaveAs). Provide a different copy path.");
            }
            if (File.Exists(targetPath) && !confirmOverwrite)
            {
                throw new BridgeException(
                    "HIGH_RISK_CONFIRMATION_REQUIRED",
                    $"Target file '{Path.GetFileName(targetPath)}' already exists. Pass confirm_overwrite_source=true to overwrite.");
            }
            savedAsCopy = true;
        }
        else
        {
            if (string.IsNullOrEmpty(currentPath))
            {
                throw new BridgeException("INVALID_PARAMETERS", "Active drawing has never been saved; provide save_as_path.");
            }
            if (!confirmOverwrite)
            {
                throw new BridgeException(
                    "HIGH_RISK_CONFIRMATION_REQUIRED",
                    "Overwriting the active source DWG requires confirm_overwrite_source=true (or pass save_as_path to save a safe copy).");
            }
            targetPath = currentPath;
            savedAsCopy = false;
        }

        using (var docLock = doc.LockDocument())
        {
            ctx.ThrowIfCancelledOrExpired();
            if (savedAsCopy)
            {
                db.SaveAs(targetPath, DwgVersion.Current);
            }
            else
            {
                // AutoCAD .NET SaveAs with bak=true / SecurityParameters handles in-place save cleanly on active doc;
                // fall back with clear actionable error if external OS lock prevents in-place overwrite.
                try
                {
                    db.SaveAs(targetPath, true, DwgVersion.Current, db.SecurityParameters);
                }
                catch (Autodesk.AutoCAD.Runtime.Exception aex)
                {
                    throw new BridgeException(
                        "TRANSACTION_FAILED",
                        $"In-place save failed ({aex.ErrorStatus}). Pass save_as_path to save a clean copy without locking conflicts.");
                }
            }
        }

        long sizeBytes = 0;
        try { if (File.Exists(targetPath)) sizeBytes = new FileInfo(targetPath).Length; } catch { }
        if (sizeBytes > 0)
        {
            router.MarkDrawingPersistedToDisk(router.GetRevisionState(db).DrawingId);
        }
        sw.Stop();
        ctx.Timings.AutocadExecuteMs = sw.Elapsed.TotalMilliseconds;

        return new SaveDrawingResultDto
        {
            SavedPath = targetPath,
            DwgVersion = DwgVersion.Current.ToString(),
            SizeBytes = sizeBytes,
            SavedAsCopy = savedAsCopy,
            DrawingTokenAfter = router.GetDrawingToken(db)
        };
    }

    public static CaptureViewResultDto CaptureView(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;

        string? outputPath = null;
        string? layoutName = null;
        BoundingBox3DDto? window = null;
        int widthPx = 1600;
        int heightPx = 1200;

        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            outputPath = ReadOptionalString(paramsElem, "output_path");
            layoutName = ReadOptionalString(paramsElem, "layout_name");
            if (paramsElem.TryGetProperty("window", out var wElem) && wElem.ValueKind == JsonValueKind.Object)
                window = JsonSerializer.Deserialize<BoundingBox3DDto>(wElem.GetRawText(), ProtocolJson.Options);
            if (paramsElem.TryGetProperty("width_px", out var wp) && wp.TryGetInt32(out var wv))
                widthPx = Math.Clamp(wv, 320, 4096);
            if (paramsElem.TryGetProperty("height_px", out var hp) && hp.TryGetInt32(out var hv))
                heightPx = Math.Clamp(hv, 240, 4096);
        }

        if (string.IsNullOrWhiteSpace(outputPath) || !outputPath.Trim().EndsWith(".png", StringComparison.OrdinalIgnoreCase))
            throw new BridgeException("INVALID_PARAMETERS", "capture_view requires output_path ending with '.png'.");

        string targetPath = Path.GetFullPath(outputPath.Trim());
        var parentDir = Path.GetDirectoryName(targetPath);
        if (!string.IsNullOrEmpty(parentDir) && !Directory.Exists(parentDir))
            Directory.CreateDirectory(parentDir);

        string resolvedLayout = string.IsNullOrWhiteSpace(layoutName)
            ? LayoutManager.Current.CurrentLayout
            : layoutName.Trim();

        int actualW = widthPx;
        int actualH = heightPx;
        object? prevBgPlot = null;

        try
        {
            prevBgPlot = AcadApp.GetSystemVariable("BACKGROUNDPLOT");
            AcadApp.SetSystemVariable("BACKGROUNDPLOT", 0);
        }
        catch { }

        try
        {
            using (doc.LockDocument())
            using (router.BeginDryRunReadOnly(db))
            using (var tr = db.TransactionManager.StartTransaction())
            {
                var layoutDict = (DBDictionary)tr.GetObject(db.LayoutDictionaryId, OpenMode.ForRead);
                string? matchedKey = null;
                foreach (DBDictionaryEntry entry in layoutDict)
                {
                    if (string.Equals(entry.Key, resolvedLayout, StringComparison.OrdinalIgnoreCase))
                    {
                        matchedKey = entry.Key;
                        break;
                    }
                }
                if (matchedKey is null)
                    throw new BridgeException("INVALID_PARAMETERS", $"Layout '{resolvedLayout}' was not found.");

                var layoutId = layoutDict.GetAt(matchedKey);
                var layout = (Layout)tr.GetObject(layoutId, OpenMode.ForRead);
                resolvedLayout = layout.LayoutName;

                var psv = PlotSettingsValidator.Current;
                using var ps = new PlotSettings(layout.ModelType);
                bool copiedFromLayout = false;
                try
                {
                    ps.CopyFrom(layout);
                    psv.SetPlotConfigurationName(ps, "PublishToWeb PNG.pc3", null);
                    copiedFromLayout = true;
                }
                catch
                {
                    // Raw minimal DXF files frequently carry uninitialized "None" PlotSettings on Model layout,
                    // causing SetPlotConfigurationName(..., null) after CopyFrom(layout) to throw eInvalidInput.
                    // Fall back cleanly to a fresh PlotSettings initialized directly against PublishToWeb PNG.pc3.
                }

                if (!copiedFromLayout)
                {
                    ps.CopyFrom(new PlotSettings(layout.ModelType));
                    psv.RefreshLists(ps);
                    psv.SetPlotConfigurationName(ps, "PublishToWeb PNG.pc3", null);
                }
                psv.RefreshLists(ps);

                var mediaNames = psv.GetCanonicalMediaNameList(ps);
                string? bestMedia = PickBestPngMedia(mediaNames, widthPx, heightPx, out actualW, out actualH);
                if (bestMedia is not null)
                {
                    try
                    {
                        psv.SetCanonicalMediaName(ps, bestMedia);
                    }
                    catch
                    {
                        psv.SetPlotConfigurationName(ps, "PublishToWeb PNG.pc3", bestMedia);
                    }
                }

                // AutoCAD PlotSettingsValidator requires PlotWindowArea + PlotType BEFORE SetStdScaleType / SetPlotCentered!
                BoundingBox3DDto? effectiveWin = window;
                if (effectiveWin is null && layout.ModelType)
                {
                    try
                    {
                        db.UpdateExt(false);
                        var emin = db.Extmin;
                        var emax = db.Extmax;
                        if (double.IsFinite(emin.X) && double.IsFinite(emax.X) && emax.X >= emin.X && emax.Y >= emin.Y &&
                            (emax.X - emin.X > 1e-3 || emax.Y - emin.Y > 1e-3))
                        {
                            double padX = Math.Max((emax.X - emin.X) * 0.06, 100.0);
                            double padY = Math.Max((emax.Y - emin.Y) * 0.06, 100.0);
                            effectiveWin = new BoundingBox3DDto
                            {
                                Min = new Point3DDto { X = emin.X - padX, Y = emin.Y - padY, Z = 0.0 },
                                Max = new Point3DDto { X = emax.X + padX, Y = emax.Y + padY, Z = 0.0 }
                            };
                        }
                    }
                    catch { }
                }

                if (effectiveWin is not null)
                {
                    double minX = Math.Min(effectiveWin.Min.X, effectiveWin.Max.X);
                    double minY = Math.Min(effectiveWin.Min.Y, effectiveWin.Max.Y);
                    double maxX = Math.Max(effectiveWin.Min.X, effectiveWin.Max.X);
                    double maxY = Math.Max(effectiveWin.Min.Y, effectiveWin.Max.Y);
                    if (maxX - minX < 1.0) { minX -= 50.0; maxX += 50.0; }
                    if (maxY - minY < 1.0) { minY -= 50.0; maxY += 50.0; }

                    Extents2d plotWin;
                    if (layout.ModelType)
                    {
                        try
                        {
                            using var view = doc.Editor.GetCurrentView();
                            var dir = view.ViewDirection.Length > 1e-9 ? view.ViewDirection : Vector3d.ZAxis;
                            var dcsToWcs = Matrix3d.PlaneToWorld(dir);
                            dcsToWcs = Matrix3d.Displacement(view.Target - Point3d.Origin) * dcsToWcs;
                            dcsToWcs = Matrix3d.Rotation(-view.ViewTwist, dir, view.Target) * dcsToWcs;
                            var wcsToDcs = dcsToWcs.Inverse();

                            var p1 = new Point3d(minX, minY, 0.0).TransformBy(wcsToDcs);
                            var p2 = new Point3d(maxX, maxY, 0.0).TransformBy(wcsToDcs);
                            plotWin = new Extents2d(
                                Math.Min(p1.X, p2.X), Math.Min(p1.Y, p2.Y),
                                Math.Max(p1.X, p2.X), Math.Max(p1.Y, p2.Y));
                        }
                        catch
                        {
                            plotWin = new Extents2d(minX, minY, maxX, maxY);
                        }
                    }
                    else
                    {
                        plotWin = new Extents2d(minX, minY, maxX, maxY);
                    }
                    psv.SetPlotWindowArea(ps, plotWin);
                    psv.SetPlotType(ps, AcadPlotType.Window);
                }
                else
                {
                    psv.SetPlotType(ps, AcadPlotType.Extents);
                }

                psv.SetUseStandardScale(ps, true);
                psv.SetStdScaleType(ps, StdScaleType.ScaleToFit);
                psv.SetPlotCentered(ps, true);
                psv.SetPlotRotation(ps, PlotRotation.Degrees000);

                var pi = new PlotInfo
                {
                    Layout = layoutId,
                    OverrideSettings = ps
                };
                var piv = new PlotInfoValidator
                {
                    MediaMatchingPolicy = MatchingPolicy.MatchEnabled
                };
                piv.Validate(pi);

                if (PlotFactory.ProcessPlotState != ProcessPlotState.NotPlotting)
                    throw new BridgeException("TRANSACTION_FAILED", "AutoCAD PlotEngine is currently busy.");

                ctx.ThrowIfCancelledOrExpired();
                using var pe = PlotFactory.CreatePublishEngine();
                pe.BeginPlot(null, null);
                pe.BeginDocument(pi, doc.Name, null, 1, true, targetPath);
                var ppi = new PlotPageInfo();
                pe.BeginPage(ppi, pi, true, null);
                pe.BeginGenerateGraphics(null);
                pe.EndGenerateGraphics(null);
                pe.EndPage(null);
                pe.EndDocument(null);
                pe.EndPlot(null);

                tr.Commit();
            }
        }
        finally
        {
            if (prevBgPlot is not null)
            {
                try { AcadApp.SetSystemVariable("BACKGROUNDPLOT", prevBgPlot); } catch { }
            }
        }

        if (!File.Exists(targetPath))
            throw new BridgeException("TRANSACTION_FAILED", $"AutoCAD PlotEngine completed without writing '{targetPath}'.");

        long sizeBytes = new FileInfo(targetPath).Length;
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new CaptureViewResultDto
        {
            DrawingToken = router.GetDrawingToken(db),
            OutputPath = targetPath,
            LayoutName = resolvedLayout,
            WidthPx = actualW,
            HeightPx = actualH,
            SizeBytes = sizeBytes,
            CaptureMethod = "autocad_plot_png",
            Window = window
        };
    }

    private static string? PickBestPngMedia(
        System.Collections.Specialized.StringCollection mediaNames,
        int targetW,
        int targetH,
        out int chosenW,
        out int chosenH)
    {
        chosenW = targetW;
        chosenH = targetH;
        string? best = null;
        double bestScore = double.PositiveInfinity;
        var rx = new Regex(@"(\d+)(?:\.\d+)?_x_(\d+)(?:\.\d+)?", RegexOptions.IgnoreCase);

        foreach (string? name in mediaNames)
        {
            if (string.IsNullOrEmpty(name)) continue;
            var m = rx.Match(name);
            if (!m.Success) continue;
            if (!int.TryParse(m.Groups[1].Value, out int mw) || !int.TryParse(m.Groups[2].Value, out int mh))
                continue;
            double score = Math.Abs(mw - targetW) + Math.Abs(mh - targetH);
            if (mw < targetW || mh < targetH) score += 2000.0;
            if (score < bestScore)
            {
                bestScore = score;
                best = name;
                chosenW = mw;
                chosenH = mh;
            }
        }
        if (best is null && mediaNames.Count > 0)
            best = mediaNames[0];
        return best;
    }

    private static Point3d ReadPoint(JsonElement parent, string propName)
    {
        if (!parent.TryGetProperty(propName, out var ptElem) || ptElem.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", $"Missing point property '{propName}'.");
        return ReadPointValue(ptElem);
    }

    private static Point3d ReadPointValue(JsonElement ptElem)
    {
        double x = ptElem.GetProperty("x").GetDouble();
        double y = ptElem.GetProperty("y").GetDouble();
        double z = ptElem.TryGetProperty("z", out var zp) && zp.ValueKind == JsonValueKind.Number ? zp.GetDouble() : 0.0;
        if (!double.IsFinite(x) || !double.IsFinite(y) || !double.IsFinite(z))
            throw new BridgeException("INVALID_GEOMETRY", "Point contains non-finite coordinates.");
        return new Point3d(x, y, z);
    }

    /// <summary>
    /// Imports 1..=20 named block definitions from an external DWG/DWT library file into the active drawing
    /// via `Database.ReadDwgFile(..., OpenForReadAndAllShare)` + `WblockCloneObjects(DuplicateRecordCloning.Ignore)`.
    /// Supports prefix/rename mapping, `skip_existing`, optional `normalize_layers_to_zero`, and full rollback via `createdBlockJournal`.
    /// </summary>
    private static void HandleImportBlockFromDwg(
        Database db,
        Transaction tr,
        BlockTable bt,
        JsonElement opElem,
        List<string> createdBlocks,
        List<(ObjectId BlockId, string Name)> createdBlockJournal,
        List<string> batchWarnings,
        RequestExecutionContext ctx)
    {
        if (!opElem.TryGetProperty("import", out var impSpec) || impSpec.ValueKind != JsonValueKind.Object)
            throw new BridgeException("INVALID_PARAMETERS", "import_block_from_dwg missing 'import' object.");

        var sourcePath = (ReadOptionalString(impSpec, "source_dwg_path") ?? string.Empty).Trim();
        if (string.IsNullOrWhiteSpace(sourcePath))
            throw new BridgeException("INVALID_PARAMETERS", "import_block_from_dwg requires 'source_dwg_path'.");
        var ext = System.IO.Path.GetExtension(sourcePath);
        if (!string.Equals(ext, ".dwg", StringComparison.OrdinalIgnoreCase)
            && !string.Equals(ext, ".dwt", StringComparison.OrdinalIgnoreCase))
            throw new BridgeException("INVALID_PARAMETERS", $"source_dwg_path must be a .dwg or .dwt file (got '{ext}').");
        if (!System.IO.File.Exists(sourcePath))
            throw new BridgeException("INVALID_PARAMETERS", $"External DWG/DWT library file not found: '{sourcePath}'.");

        var prefix = (ReadOptionalString(impSpec, "prefix") ?? string.Empty).Trim();
        bool skipExisting = impSpec.TryGetProperty("skip_existing", out var se) && se.ValueKind == JsonValueKind.True;
        bool normalizeLayer0 = impSpec.TryGetProperty("normalize_layers_to_zero", out var nl) && nl.ValueKind == JsonValueKind.True;

        var renameMap = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        if (impSpec.TryGetProperty("rename_map", out var rm) && rm.ValueKind == JsonValueKind.Object)
        {
            foreach (var prop in rm.EnumerateObject())
            {
                if (prop.Value.ValueKind == JsonValueKind.String && !string.IsNullOrWhiteSpace(prop.Value.GetString()))
                    renameMap[prop.Name.Trim()] = prop.Value.GetString()!.Trim();
            }
        }

        if (!impSpec.TryGetProperty("block_names", out var bnArr) || bnArr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "import_block_from_dwg requires 'block_names' array (1..=20).");

        var requestedNames = new List<string>();
        var seenReq = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in bnArr.EnumerateArray())
        {
            var raw = (item.GetString() ?? string.Empty).Trim();
            if (string.IsNullOrWhiteSpace(raw))
                throw new BridgeException("INVALID_PARAMETERS", "import_block_from_dwg contains empty block name.");
            if (seenReq.Add(raw))
                requestedNames.Add(raw);
        }
        if (requestedNames.Count == 0 || requestedNames.Count > 20)
            throw new BridgeException("INVALID_PARAMETERS", $"import_block_from_dwg requires 1..=20 block_names (got {requestedNames.Count}).");

        var toClone = new List<(ObjectId SourceId, string SourceName, string TargetName)>();
        var seenTargetNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        using var extDb = new Database(false, true);
        try
        {
            extDb.ReadDwgFile(sourcePath, FileOpenMode.OpenForReadAndAllShare, true, "");
        }
        catch (System.Exception ex)
        {
            throw new BridgeException("BRIDGE_ERROR", $"Failed to read external DWG '{sourcePath}': {ex.Message}");
        }

        if (extDb.Insunits != db.Insunits)
        {
            batchWarnings.Add(
                $"Unit mismatch between library '{System.IO.Path.GetFileName(sourcePath)}' ({extDb.Insunits}) and active drawing ({db.Insunits}); verify insertion scale when calling insert_blocks.");
        }

        using (var srcTr = extDb.TransactionManager.StartTransaction())
        {
            var srcBt = (BlockTable)srcTr.GetObject(extDb.BlockTableId, OpenMode.ForRead);
            foreach (var srcName in requestedNames)
            {
                ctx.ThrowIfCancelledOrExpired();
                if (!srcBt.Has(srcName))
                    throw new BridgeException("INVALID_PARAMETERS", $"Block '{srcName}' was not found in library '{sourcePath}'.");

                var srcBtrId = srcBt[srcName];
                var srcBtr = (BlockTableRecord)srcTr.GetObject(srcBtrId, OpenMode.ForRead);
                if (srcBtr.IsLayout || srcBtr.IsAnonymous || srcBtr.IsFromExternalReference || srcBtr.IsFromOverlayReference || srcBtr.Name.StartsWith("*"))
                    throw new BridgeException("INVALID_PARAMETERS", $"Block '{srcName}' in library is a layout, Xref, or anonymous block and cannot be imported.");

                var targetName = renameMap.TryGetValue(srcName, out var customName) ? customName : (prefix + srcBtr.Name);
                ValidateBlockSymbolName(targetName, "Imported block target name");
                if (!seenTargetNames.Add(targetName))
                    throw new BridgeException("INVALID_PARAMETERS", $"Duplicate target block name '{targetName}' in import_block_from_dwg batch.");

                if (bt.Has(targetName))
                {
                    if (skipExisting)
                    {
                        batchWarnings.Add($"Skipped block '{targetName}' because a definition with that name already exists in the active drawing.");
                        continue;
                    }
                    throw new BridgeException(
                        "INVALID_PARAMETERS",
                        $"Target block '{targetName}' already exists in active drawing; pass skip_existing=true or rename_map/prefix to avoid conflict.");
                }

                // If cloning under a new name while original source name already exists in target DB,
                // WblockCloneObjects with Ignore would skip the BTR unless we temporarily clone via a unique staging name or distinct ID.
                if (!string.Equals(srcBtr.Name, targetName, StringComparison.OrdinalIgnoreCase) && bt.Has(srcBtr.Name))
                {
                    srcBtr.UpgradeOpen();
                    srcBtr.Name = targetName;
                }

                toClone.Add((srcBtrId, srcName, targetName));
            }
            srcTr.Commit();
        }

        if (toClone.Count == 0)
            return;

        var idCol = new ObjectIdCollection();
        foreach (var item in toClone)
            idCol.Add(item.SourceId);

        var idMap = new IdMapping();
        extDb.WblockCloneObjects(idCol, bt.ObjectId, idMap, DuplicateRecordCloning.Ignore, false);

        foreach (var item in toClone)
        {
            ctx.ThrowIfCancelledOrExpired();
            if (!idMap.Contains(item.SourceId))
                throw new BridgeException("BRIDGE_ERROR", $"Failed to clone block '{item.SourceName}' into active drawing.");

            var pair = idMap[item.SourceId];
            if (!pair.IsCloned || pair.Value.IsNull)
                throw new BridgeException("BRIDGE_ERROR", $"Block '{item.SourceName}' was not cloned (conflict with existing symbol table record).");

            var clonedBtr = (BlockTableRecord)tr.GetObject(pair.Value, OpenMode.ForWrite);
            if (!string.Equals(clonedBtr.Name, item.TargetName, StringComparison.OrdinalIgnoreCase))
                clonedBtr.Name = item.TargetName;

            if (normalizeLayer0)
            {
                foreach (ObjectId entId in clonedBtr)
                {
                    if (tr.GetObject(entId, OpenMode.ForWrite, false) is Entity ent && !ent.IsErased)
                    {
                        try
                        {
                            ent.Layer = "0";
                            ent.ColorIndex = 256; // ByLayer
                        }
                        catch { /* preserve immutable sub-entities if any */ }
                    }
                }
            }

            createdBlocks.Add(item.TargetName);
            createdBlockJournal.Add((pair.Value, item.TargetName));
        }
    }

    private static string? ReadOptionalString(JsonElement parent, string propName) =>
        parent.TryGetProperty(propName, out var p) && p.ValueKind == JsonValueKind.String ? p.GetString() : null;

    private static int? ReadOptionalInt(JsonElement parent, string propName) =>
        parent.TryGetProperty(propName, out var p) && p.TryGetInt32(out var v) ? v : null;
}
