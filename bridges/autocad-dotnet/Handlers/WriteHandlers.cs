using System.Diagnostics;
using System.Globalization;
using System.IO;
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
        var createdLayers = new List<string>();
        var modifiedLayers = new List<string>();
        var modifiedLayerSnapshots = new List<LayerSnapshot>();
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
                    case "create_texts":
                        HandleCreateTexts(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
                        break;
                    case "create_mtexts":
                    case "create_m_texts":
                        HandleCreateMTexts(db, tr, ms, opElem, createdHandles, postFingerprints, ctx);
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
                    case "manage_layers":
                        HandleManageLayers(db, tr, opElem, createdLayers, modifiedLayers, modifiedLayerSnapshots, ctx);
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
            CreatedLayers = createdLayers,
            ModifiedLayerSnapshots = modifiedLayerSnapshots,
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
            CreatedLayers = createdLayers,
            ModifiedLayers = modifiedLayers,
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
        var restoredLayers = new List<string>();
        var removedCreatedLayers = new List<string>();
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

            // Restore modified layers and erase newly created layers (if unused)
            if (journal.ModifiedLayerSnapshots.Count > 0 || journal.CreatedLayers.Count > 0)
            {
                var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
                for (int i = journal.ModifiedLayerSnapshots.Count - 1; i >= 0; i--)
                {
                    var ls = journal.ModifiedLayerSnapshots[i];
                    if (lt.Has(ls.Name))
                    {
                        var ltr = (LayerTableRecord)tr.GetObject(lt[ls.Name], OpenMode.ForWrite);
                        ltr.Color = AcadColor.FromColorIndex(ColorMethod.ByAci, ls.ColorIndex);
                        if (!ls.LinetypeObjectId.IsNull && !ls.LinetypeObjectId.IsErased)
                            ltr.LinetypeObjectId = ls.LinetypeObjectId;
                        ltr.LineWeight = ls.LineWeight;
                        ltr.IsOff = ls.IsOff;
                        if (lt[ls.Name] != db.Clayer) ltr.IsFrozen = ls.IsFrozen;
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
            RestoredLayers = restoredLayers,
            RemovedCreatedLayers = removedCreatedLayers,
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
                  .Append("|p=").Append(tb.Position.X.ToString("R", ci)).Append(',').Append(tb.Position.Y.ToString("R", ci));
                break;
            case BlockReference br:
                sb.Append("|blk=").Append(br.Name)
                  .Append("|p=").Append(br.Position.X.ToString("R", ci)).Append(',').Append(br.Position.Y.ToString("R", ci))
                  .Append("|r=").Append(br.Rotation.ToString("R", ci));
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

            var h = dbt.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(dbt);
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

            var h = br.Handle.ToString();
            createdHandles.Add(h);
            postFingerprints[h] = ComputeEntityFingerprint(br);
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
            var pos = ReadPoint(item, "position");
            var title = ReadOptionalString(item, "title");
            var headers = new List<string>();
            if (item.TryGetProperty("headers", out var hdrArr) && hdrArr.ValueKind == JsonValueKind.Array)
            {
                foreach (var hElem in hdrArr.EnumerateArray())
                {
                    headers.Add(hElem.ValueKind == JsonValueKind.String ? (hElem.GetString() ?? string.Empty) : hElem.ToString());
                }
            }
            if (headers.Count == 0 || headers.Count > 32)
                throw new BridgeException("INVALID_PARAMETERS", "create_tables requires 1..=32 column headers.");

            var rows = new List<List<string>>();
            if (item.TryGetProperty("rows", out var rowsArr) && rowsArr.ValueKind == JsonValueKind.Array)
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
                ? rhP.GetDouble() : 350.0;
            double colWidth = item.TryGetProperty("column_width", out var cwP) && cwP.ValueKind == JsonValueKind.Number
                ? cwP.GetDouble() : 1800.0;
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

            bool hasTitle = !string.IsNullOrWhiteSpace(title);
            int totalRows = (hasTitle ? 1 : 0) + 1 + rows.Count;
            int totalCols = headers.Count;

            var table = new Table();
            table.SetDatabaseDefaults(db);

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
            else
            {
                table.TableStyle = db.Tablestyle;
            }

            table.SetSize(totalRows, totalCols);
            table.Position = pos;
            table.SetRowHeight(rowHeight);
            table.SetColumnWidth(colWidth);

            for (int c = 0; c < totalCols; c++)
            {
                if (c < colWidths.Count && colWidths[c] > 1e-4)
                {
                    table.Columns[c].Width = colWidths[c];
                }
            }

            int rowOffset = 0;
            if (hasTitle)
            {
                if (totalCols > 1)
                {
                    table.MergeCells(CellRange.Create(table, 0, 0, 0, totalCols - 1));
                }
                table.Cells[0, 0].TextString = title!;
                table.Cells[0, 0].TextHeight = textHeight * 1.25;
                table.Cells[0, 0].Alignment = CellAlignment.MiddleCenter;
                table.Rows[0].Height = rowHeight * 1.35;
                rowOffset = 1;
            }

            // Header row
            for (int c = 0; c < totalCols; c++)
            {
                table.Cells[rowOffset, c].TextString = headers[c];
                table.Cells[rowOffset, c].TextHeight = textHeight;
                table.Cells[rowOffset, c].Alignment = CellAlignment.MiddleCenter;
            }
            table.Rows[rowOffset].Height = rowHeight * 1.15;

            // Data rows
            for (int r = 0; r < rows.Count; r++)
            {
                int targetRow = rowOffset + 1 + r;
                var rowData = rows[r];
                for (int c = 0; c < totalCols; c++)
                {
                    string val = c < rowData.Count ? rowData[c] : string.Empty;
                    table.Cells[targetRow, c].TextString = val;
                    table.Cells[targetRow, c].TextHeight = textHeight;
                    table.Cells[targetRow, c].Alignment = CellAlignment.MiddleLeft;
                }
                table.Rows[targetRow].Height = rowHeight;
            }

            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));
            if (layer is not null) table.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) table.ColorIndex = aci;

            table.GenerateLayout();
            ms.AppendEntity(table);
            tr.AddNewlyCreatedDBObject(table, true);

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
        List<LayerSnapshot> modifiedSnapshots,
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

            LayerTableRecord ltr;
            bool isNew = false;
            if (lt.Has(name))
            {
                ltr = (LayerTableRecord)tr.GetObject(lt[name], OpenMode.ForRead);
                if (ltr.IsDependent)
                    throw new BridgeException("XREF_READ_ONLY", $"Layer '{ltr.Name}' is Xref-dependent.", layer: ltr.Name);
                modifiedSnapshots.Add(new LayerSnapshot
                {
                    Name = ltr.Name,
                    ColorIndex = ltr.Color.ColorIndex,
                    LinetypeObjectId = ltr.LinetypeObjectId,
                    LineWeight = ltr.LineWeight,
                    IsOff = ltr.IsOff,
                    IsFrozen = ltr.IsFrozen,
                    IsLocked = ltr.IsLocked,
                    IsPlottable = ltr.IsPlottable
                });
                ltr.UpgradeOpen();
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
                    newVerts.Add((new Point2d(vx, vy), vb, sw, ew));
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
                    vertPl.SetPointAt(vIdx, new Point2d(vx, vy));
                    if (mv.TryGetProperty("bulge", out var bp) && bp.ValueKind == JsonValueKind.Number)
                        vertPl.SetBulgeAt(vIdx, bp.GetDouble());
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
                if (dbt.HorizontalMode != TextHorizontalMode.TextLeft || dbt.VerticalMode != TextVerticalMode.TextBase)
                {
                    try { dbt.AdjustAlignment(dbt.Database); } catch { }
                }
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

                using var ps = new PlotSettings(layout.ModelType);
                ps.CopyFrom(layout);
                var psv = PlotSettingsValidator.Current;
                psv.SetPlotConfigurationName(ps, "PublishToWeb PNG.pc3", null);
                psv.RefreshLists(ps);

                var mediaNames = psv.GetCanonicalMediaNameList(ps);
                string? bestMedia = PickBestPngMedia(mediaNames, widthPx, heightPx, out actualW, out actualH);
                if (bestMedia is not null)
                    psv.SetCanonicalMediaName(ps, bestMedia);

                psv.SetPlotCentered(ps, true);
                psv.SetUseStandardScale(ps, true);
                psv.SetStdScaleType(ps, StdScaleType.ScaleToFit);
                psv.SetPlotRotation(ps, PlotRotation.Degrees000);

                if (window is not null)
                {
                    double minX = Math.Min(window.Min.X, window.Max.X);
                    double minY = Math.Min(window.Min.Y, window.Max.Y);
                    double maxX = Math.Max(window.Min.X, window.Max.X);
                    double maxY = Math.Max(window.Min.Y, window.Max.Y);

                    Extents2d plotWin;
                    if (layout.ModelType)
                    {
                        // Convert WCS window corners into active viewport DCS coordinates required by SetPlotWindowArea
                        using var view = doc.Editor.GetCurrentView();
                        var dcsToWcs = Matrix3d.PlaneToWorld(view.ViewDirection);
                        dcsToWcs = Matrix3d.Displacement(view.Target - Point3d.Origin) * dcsToWcs;
                        dcsToWcs = Matrix3d.Rotation(-view.ViewTwist, view.ViewDirection, view.Target) * dcsToWcs;
                        var wcsToDcs = dcsToWcs.Inverse();

                        var p1 = new Point3d(minX, minY, 0.0).TransformBy(wcsToDcs);
                        var p2 = new Point3d(maxX, maxY, 0.0).TransformBy(wcsToDcs);
                        plotWin = new Extents2d(
                            Math.Min(p1.X, p2.X), Math.Min(p1.Y, p2.Y),
                            Math.Max(p1.X, p2.X), Math.Max(p1.Y, p2.Y));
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

    private static string? ReadOptionalString(JsonElement parent, string propName) =>
        parent.TryGetProperty(propName, out var p) && p.ValueKind == JsonValueKind.String ? p.GetString() : null;

    private static int? ReadOptionalInt(JsonElement parent, string propName) =>
        parent.TryGetProperty(propName, out var p) && p.TryGetInt32(out var v) ? v : null;
}
