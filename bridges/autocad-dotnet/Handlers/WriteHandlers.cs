using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text;
using System.Text.Json;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.Geometry;

namespace KtsData.AutoCadMcp.Bridge.Handlers;

public static class WriteHandlers
{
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
        var currentToken = router.GetDrawingToken(db);
        if (!string.Equals(currentToken, batch.DrawingToken, StringComparison.Ordinal))
        {
            throw new BridgeException(
                "DRAWING_TOKEN_MISMATCH",
                $"Active drawing changed (expected '{batch.DrawingToken}', current '{currentToken}'). Re-inspect drawing_info.");
        }

        var createdHandles = new List<string>();
        var modifiedHandles = new List<string>();
        var deletedHandles = new List<string>();
        var modifiedSnapshots = new List<EntitySnapshot>();
        var postFingerprints = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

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
            DrawingId = router.GetRevisionState(db).DrawingId,
            CreatedHandles = createdHandles,
            ModifiedSnapshots = modifiedSnapshots,
            DeletedHandles = deletedHandles,
            PostExecutionFingerprints = postFingerprints
        });

        return new ExecuteBatchResultDto
        {
            ExecutionId = batch.ExecutionId,
            DrawingTokenBefore = currentToken,
            DrawingTokenAfter = tokenAfter,
            CreatedHandles = createdHandles,
            ModifiedHandles = modifiedHandles,
            DeletedHandles = deletedHandles,
            TransactionCommitted = true,
            RollbackAvailable = true
        };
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

                var actualFp = ent.IsErased ? "ERASED" : ComputeEntityFingerprint(ent);
                if (!string.Equals(actualFp, expectedFp, StringComparison.Ordinal))
                {
                    conflicts.Add($"{h}: state changed externally after execution (expected={expectedFp}, actual={actualFp})");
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
                        RestoreEntitySnapshot(ent, snap);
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

            ctx.ThrowIfCancelledOrExpired();
            tr.Commit();
        }

        // Consume journal only after successful commit
        router.RemoveJournal(req.ExecutionId);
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
            ConflictsOverridden = conflicts,
            DrawingTokenAfter = tokenAfter,
            Verified = true
        };
    }

    internal static string ComputeEntityFingerprint(Entity ent)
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
                  .Append("|el=").Append(pl.Elevation.ToString("R", ci));
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var pt = pl.GetPoint2dAt(i);
                    sb.Append(';').Append(pt.X.ToString("R", ci)).Append(',')
                      .Append(pt.Y.ToString("R", ci)).Append(',')
                      .Append(pl.GetBulgeAt(i).ToString("R", ci));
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

        foreach (var item in arr.EnumerateArray())
        {
            ctx.ThrowIfCancelledOrExpired();
            var rawHandle = item.GetProperty("handle").GetString()
                ?? throw new BridgeException("INVALID_PARAMETERS", "Modification missing handle.");

            var ent = ResolveMutableEntity(db, tr, rawHandle);
            snapshots.Add(CaptureEntitySnapshot(ent));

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

            if (item.TryGetProperty("closed", out var clProp) &&
                (clProp.ValueKind == JsonValueKind.True || clProp.ValueKind == JsonValueKind.False) &&
                ent is Polyline modPl)
            {
                modPl.Closed = clProp.GetBoolean();
            }

            if (item.TryGetProperty("text_content", out var txtProp) && txtProp.ValueKind == JsonValueKind.String)
            {
                var newText = txtProp.GetString() ?? string.Empty;
                if (ent is DBText dbt) dbt.TextString = newText;
                else if (ent is MText mtxt) mtxt.Contents = newText;
            }

            var h = ent.Handle.ToString();
            modifiedHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(ent);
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

    private static EntitySnapshot CaptureEntitySnapshot(Entity ent)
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
                TextContent = dbt.TextString
            },
            MText mtxt => new EntitySnapshot
            {
                Handle = ent.Handle.ToString(),
                Layer = ent.Layer,
                ColorIndex = ent.ColorIndex,
                Kind = "m_text",
                TextContent = mtxt.Contents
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

    private static void RestoreEntitySnapshot(Entity ent, EntitySnapshot snap)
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
            case DBText dbt when snap.TextContent is not null:
                dbt.TextString = snap.TextContent;
                break;
            case MText mtxt when snap.TextContent is not null:
                mtxt.Contents = snap.TextContent;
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

    private static string? ReadOptionalString(JsonElement parent, string propName) =>
        parent.TryGetProperty(propName, out var p) && p.ValueKind == JsonValueKind.String ? p.GetString() : null;

    private static int? ReadOptionalInt(JsonElement parent, string propName) =>
        parent.TryGetProperty(propName, out var p) && p.TryGetInt32(out var v) ? v : null;
}
