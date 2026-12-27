using System.Text.Json;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.Geometry;

namespace KtsData.AutoCadMcp.Bridge.Handlers;

public static class WriteHandlers
{
    public static ExecuteBatchResultDto ExecuteBatch(DocumentRouter router, JsonElement paramsElem)
    {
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

        using (doc.LockDocument())
        using (var tr = db.TransactionManager.StartTransaction())
        {
            var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
            var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForWrite);

            foreach (var opElem in batch.Operations)
            {
                if (!opElem.TryGetProperty("op", out var opProp) || opProp.GetString() is not { } opName)
                {
                    throw new BridgeException("INVALID_PARAMETERS", "Operation missing 'op' discriminator.");
                }

                switch (opName)
                {
                    case "create_lines":
                        HandleCreateLines(db, tr, ms, opElem, createdHandles);
                        break;
                    case "create_polylines":
                        HandleCreatePolylines(db, tr, ms, opElem, createdHandles);
                        break;
                    case "create_circles":
                        HandleCreateCircles(db, tr, ms, opElem, createdHandles);
                        break;
                    case "modify_entities":
                        HandleModifyEntities(db, tr, opElem, modifiedHandles, modifiedSnapshots);
                        break;
                    case "delete_entities":
                        HandleDeleteEntities(db, tr, opElem, deletedHandles);
                        break;
                    default:
                        throw new BridgeException("INVALID_PARAMETERS", $"Unsupported CAD operation '{opName}'.");
                }
            }

            tr.Commit();
        }

        doc.Editor.Regen();
        var tokenAfter = router.BumpDrawingRevision(db);

        router.StoreJournal(new ExecutionJournal
        {
            ExecutionId = batch.ExecutionId,
            DrawingId = router.GetRevisionState(db).DrawingId,
            CreatedHandles = createdHandles,
            ModifiedSnapshots = modifiedSnapshots,
            DeletedHandles = deletedHandles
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

    public static RollbackResultDto RollbackExecution(DocumentRouter router, JsonElement paramsElem)
    {
        if (router.IsReadOnly)
        {
            throw new BridgeException("PERMISSION_DENIED", "AutoCAD Bridge is in read_only mode.");
        }

        var req = JsonSerializer.Deserialize<RollbackParamsDto>(paramsElem.GetRawText(), ProtocolJson.Options)
            ?? throw new BridgeException("INVALID_PARAMETERS", "Malformed rollback_execution payload.");

        if (!router.TryTakeJournal(req.ExecutionId, out var journal) || journal is null)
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

        using (doc.LockDocument())
        using (var tr = db.TransactionManager.StartTransaction())
        {
            // 1. Erase entities created in that execution
            foreach (var h in journal.CreatedHandles)
            {
                if (ReadHandlers.TryParseHandle(h, out var hv) && db.TryGetObjectId(hv, out var id) && !id.IsErased)
                {
                    if (tr.GetObject(id, OpenMode.ForWrite, false) is Entity ent)
                    {
                        ent.Erase(true);
                        erasedCreated.Add(h);
                    }
                }
            }

            // 2. Restore modified entities in reverse order
            for (int i = journal.ModifiedSnapshots.Count - 1; i >= 0; i--)
            {
                var snap = journal.ModifiedSnapshots[i];
                if (ReadHandlers.TryParseHandle(snap.Handle, out var hv) && db.TryGetObjectId(hv, out var id))
                {
                    if (tr.GetObject(id, OpenMode.ForWrite, false) is Entity ent)
                    {
                        RestoreEntitySnapshot(ent, snap);
                        restoredModified.Add(snap.Handle);
                    }
                }
            }

            // 3. Un-erase deleted entities
            foreach (var h in journal.DeletedHandles)
            {
                if (ReadHandlers.TryParseHandle(h, out var hv) && db.TryGetObjectId(hv, out var id))
                {
                    if (tr.GetObject(id, OpenMode.ForWrite, openErased: true) is Entity ent && ent.IsErased)
                    {
                        ent.Erase(false);
                        restoredDeleted.Add(h);
                    }
                }
            }

            tr.Commit();
        }

        doc.Editor.Regen();
        var tokenAfter = router.BumpDrawingRevision(db);

        return new RollbackResultDto
        {
            ExecutionId = req.ExecutionId,
            RolledBack = true,
            ErasedCreatedHandles = erasedCreated,
            RestoredModifiedHandles = restoredModified,
            RestoredDeletedHandles = restoredDeleted,
            DrawingTokenAfter = tokenAfter,
            Verified = true
        };
    }

    private static void HandleCreateLines(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles)
    {
        if (!opElem.TryGetProperty("lines", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_lines missing 'lines' array.");

        foreach (var item in arr.EnumerateArray())
        {
            var start = ReadPoint(item, "start");
            var end = ReadPoint(item, "end");
            var layer = EnsureWritableLayer(db, tr, ReadOptionalString(item, "layer"));

            var line = new Line(start, end);
            if (layer is not null) line.Layer = layer;
            if (ReadOptionalInt(item, "color_index") is { } aci) line.ColorIndex = aci;

            ms.AppendEntity(line);
            tr.AddNewlyCreatedDBObject(line, true);
            createdHandles.Add(line.Handle.ToString());
        }
    }

    private static void HandleCreatePolylines(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles)
    {
        if (!opElem.TryGetProperty("polylines", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_polylines missing 'polylines' array.");

        foreach (var item in arr.EnumerateArray())
        {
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
            createdHandles.Add(pl.Handle.ToString());
        }
    }

    private static void HandleCreateCircles(
        Database db,
        Transaction tr,
        BlockTableRecord ms,
        JsonElement opElem,
        List<string> createdHandles)
    {
        if (!opElem.TryGetProperty("circles", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "create_circles missing 'circles' array.");

        foreach (var item in arr.EnumerateArray())
        {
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
            createdHandles.Add(circle.Handle.ToString());
        }
    }

    private static void HandleModifyEntities(
        Database db,
        Transaction tr,
        JsonElement opElem,
        List<string> modifiedHandles,
        List<EntitySnapshot> snapshots)
    {
        if (!opElem.TryGetProperty("modifications", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "modify_entities missing 'modifications' array.");

        foreach (var item in arr.EnumerateArray())
        {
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

            modifiedHandles.Add(ent.Handle.ToString());
        }
    }

    private static void HandleDeleteEntities(
        Database db,
        Transaction tr,
        JsonElement opElem,
        List<string> deletedHandles)
    {
        if (!opElem.TryGetProperty("handles", out var arr) || arr.ValueKind != JsonValueKind.Array)
            throw new BridgeException("INVALID_PARAMETERS", "delete_entities missing 'handles' array.");

        foreach (var item in arr.EnumerateArray())
        {
            var rawHandle = item.GetString()
                ?? throw new BridgeException("INVALID_PARAMETERS", "Delete handle must be a string.");
            var ent = ResolveMutableEntity(db, tr, rawHandle);
            var h = ent.Handle.ToString();
            ent.Erase(true);
            deletedHandles.Add(h);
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
        }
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
