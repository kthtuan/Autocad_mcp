using System.Diagnostics;
using System.IO;
using System.Text.Json;
using Autodesk.AutoCAD.ApplicationServices;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.EditorInput;
using Autodesk.AutoCAD.Geometry;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

namespace KtsData.AutoCadMcp.Bridge.Handlers;

public static class ReadHandlers
{
    public static object RemoteStatus(DocumentRouter router)
    {
        var docs = AcadApp.DocumentManager;
        var active = docs.MdiActiveDocument;
        return new Dictionary<string, object?>
        {
            ["connected"] = true,
            ["bridge_version"] = ProtocolJson.BridgeVersion,
            ["protocol_version"] = ProtocolJson.ProtocolVersion,
            ["autocad_version"] = AcadApp.Version?.ToString() ?? "unknown",
            ["autocad_product"] = "Autodesk AutoCAD",
            ["pipe_name"] = router.PipeName,
            ["permission_mode"] = router.PermissionModeString,
            ["open_drawing_count"] = docs.Count,
            ["active_drawing_name"] = active is not null ? Path.GetFileName(active.Name) : null,
            ["supported_methods"] = DocumentRouter.SupportedMethods,
            ["simulated"] = false
        };
    }

    public static DrawingInfoDto DrawingInfo(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var res = BuildDrawingInfo(router, doc, isActive: true);
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
        return res;
    }

    public static object ListOpenDrawings(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var active = AcadApp.DocumentManager.MdiActiveDocument;
        var list = new List<DrawingInfoDto>();
        foreach (Document doc in AcadApp.DocumentManager)
        {
            list.Add(BuildDrawingInfo(router, doc, ReferenceEquals(doc, active)));
        }
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
        return new Dictionary<string, object?> { ["drawings"] = list };
    }

    public static object GetSelection(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var drawingId = router.GetRevisionState(db).DrawingId;
        var entities = new List<CadEntityDto>();

        var selResult = doc.Editor.SelectImplied();
        if (selResult.Status == PromptStatus.OK && selResult.Value is not null)
        {
            using var tr = db.TransactionManager.StartTransaction();
            var lockedLayers = CollectLockedLayerNames(db, tr);
            foreach (ObjectId id in selResult.Value.GetObjectIds())
            {
                if (tr.GetObject(id, OpenMode.ForRead, false) is Entity ent)
                {
                    entities.Add(SerializeEntity(ent, db, drawingId, lockedLayers));
                }
            }
            tr.Commit();
        }

        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["count"] = entities.Count,
            ["entities"] = entities
        };
    }

    public static object InspectEntities(DocumentRouter router, JsonElement paramsElem, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var handles = new List<string>();
        if (paramsElem.ValueKind == JsonValueKind.Object &&
            paramsElem.TryGetProperty("handles", out var arr) &&
            arr.ValueKind == JsonValueKind.Array)
        {
            foreach (var item in arr.EnumerateArray())
            {
                if (item.ValueKind == JsonValueKind.String && item.GetString() is { } s)
                {
                    handles.Add(s.Trim());
                }
            }
        }

        if (handles.Count == 0 || handles.Count > 200)
        {
            throw new BridgeException("INVALID_PARAMETERS", "inspect_entities requires 1..=200 handles.");
        }

        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var drawingId = router.GetRevisionState(db).DrawingId;
        var entities = new List<CadEntityDto>();
        var missing = new List<string>();

        using var tr = db.TransactionManager.StartTransaction();
        var lockedLayers = CollectLockedLayerNames(db, tr);

        foreach (var raw in handles)
        {
            ctx.ThrowIfCancelledOrExpired();
            if (!TryParseHandle(raw, out var handleVal) ||
                !db.TryGetObjectId(handleVal, out var objId) ||
                objId.IsErased ||
                objId.IsNull)
            {
                missing.Add(raw);
                continue;
            }

            if (tr.GetObject(objId, OpenMode.ForRead, false) is Entity ent && !ent.IsErased)
            {
                entities.Add(SerializeEntity(ent, db, drawingId, lockedLayers));
            }
            else
            {
                missing.Add(raw);
            }
        }

        tr.Commit();
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["entities"] = entities,
            ["missing_handles"] = missing
        };
    }

    public static object QueryEntities(DocumentRouter router, JsonElement paramsElem, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var drawingId = router.GetRevisionState(db).DrawingId;

        HashSet<string>? typeFilter = null;
        HashSet<string>? layerFilter = null;
        string? spaceFilter = null;
        BoundingBox3DDto? window = null;
        int limit = 200;
        int offset = 0;
        int maxResponseBytes = 8 * 1024 * 1024; // Soft budget safely below 32 MiB hard frame cap

        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            if (paramsElem.TryGetProperty("entity_types", out var tf) && tf.ValueKind == JsonValueKind.Array)
            {
                typeFilter = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (var e in tf.EnumerateArray())
                {
                    if (e.ValueKind == JsonValueKind.String && e.GetString() is { } s)
                        typeFilter.Add(s);
                }
            }

            if (paramsElem.TryGetProperty("layers", out var lf) && lf.ValueKind == JsonValueKind.Array)
            {
                layerFilter = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (var e in lf.EnumerateArray())
                {
                    if (e.ValueKind == JsonValueKind.String && e.GetString() is { } s)
                        layerFilter.Add(s);
                }
            }

            if (paramsElem.TryGetProperty("space", out var sf) && sf.ValueKind == JsonValueKind.String)
            {
                spaceFilter = sf.GetString();
            }

            if (paramsElem.TryGetProperty("window", out var wf) && wf.ValueKind == JsonValueKind.Object)
            {
                window = JsonSerializer.Deserialize<BoundingBox3DDto>(wf.GetRawText(), ProtocolJson.Options);
            }

            if (paramsElem.TryGetProperty("limit", out var lim) && lim.TryGetInt32(out var lVal))
            {
                limit = Math.Clamp(lVal, 1, 5000);
            }

            if (paramsElem.TryGetProperty("offset", out var off) && off.TryGetInt32(out var oVal))
            {
                offset = Math.Max(0, oVal);
            }

            if (paramsElem.TryGetProperty("max_response_bytes", out var mrb) && mrb.TryGetInt32(out var mbVal))
            {
                maxResponseBytes = Math.Clamp(mbVal, 64 * 1024, 24 * 1024 * 1024);
            }
        }

        var matched = new List<CadEntityDto>();
        int totalMatched = 0;
        int estimatedBytes = 1024;
        bool truncatedForFrameBudget = false;
        int scanned = 0;

        using var tr = db.TransactionManager.StartTransaction();
        var lockedLayers = CollectLockedLayerNames(db, tr);
        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        var spaceName = string.Equals(spaceFilter, "paper_space", StringComparison.OrdinalIgnoreCase)
            ? BlockTableRecord.PaperSpace
            : BlockTableRecord.ModelSpace;
        var btr = (BlockTableRecord)tr.GetObject(bt[spaceName], OpenMode.ForRead);

        foreach (ObjectId id in btr)
        {
            if ((++scanned & 0x3FF) == 0)
            {
                ctx.ThrowIfCancelledOrExpired();
            }
            if (id.IsErased) continue;
            if (tr.GetObject(id, OpenMode.ForRead, false) is not Entity ent) continue;

            if (layerFilter is not null && !layerFilter.Contains(ent.Layer))
                continue;

            var kindKey = ClassifyEntityKindKey(ent);
            if (typeFilter is not null && !typeFilter.Contains(kindKey))
                continue;

            BoundingBox3DDto? bounds = window is not null ? TryGetBounds(ent) : null;
            if (window is not null)
            {
                if (bounds is null || !Intersects2D(bounds, window))
                    continue;
            }

            totalMatched++;
            if (totalMatched > offset && matched.Count < limit && !truncatedForFrameBudget)
            {
                var dto = SerializeEntity(ent, db, drawingId, lockedLayers, bounds);
                int est = EstimateEntityJsonBytes(dto);
                if (matched.Count > 0 && estimatedBytes + est > maxResponseBytes)
                {
                    truncatedForFrameBudget = true;
                }
                else
                {
                    matched.Add(dto);
                    estimatedBytes += est;
                }
            }
        }

        tr.Commit();
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        bool hasMore = offset + matched.Count < totalMatched;
        int? nextOffset = hasMore ? offset + matched.Count : null;
        string? nextCursor = nextOffset.HasValue ? $"offset:{nextOffset.Value}" : null;

        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["total_matched"] = totalMatched,
            ["returned_count"] = matched.Count,
            ["offset"] = offset,
            ["has_more"] = hasMore,
            ["next_offset"] = nextOffset,
            ["next_cursor"] = nextCursor,
            ["truncated_for_frame_budget"] = truncatedForFrameBudget,
            ["filter"] = new Dictionary<string, object?>
            {
                ["limit"] = limit,
                ["offset"] = offset,
                ["max_response_bytes"] = maxResponseBytes
            },
            ["entities"] = matched
        };
    }

    public static object ListLayers(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var layers = new List<LayerInfoDto>();
        var entityCounts = new Dictionary<string, ulong>(StringComparer.OrdinalIgnoreCase);

        using var tr = db.TransactionManager.StartTransaction();

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForRead);
        foreach (ObjectId id in ms)
        {
            if (id.IsErased) continue;
            if (tr.GetObject(id, OpenMode.ForRead, false) is Entity ent)
            {
                entityCounts.TryGetValue(ent.Layer, out var c);
                entityCounts[ent.Layer] = c + 1;
            }
        }

        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        var ltt = (LinetypeTable)tr.GetObject(db.LinetypeTableId, OpenMode.ForRead);

        foreach (ObjectId lid in lt)
        {
            if (lid.IsErased) continue;
            var ltr = (LayerTableRecord)tr.GetObject(lid, OpenMode.ForRead);
            string linetypeName = "Continuous";
            if (!ltr.LinetypeObjectId.IsNull && ltt.Has(ltr.LinetypeObjectId))
            {
                var lrec = (LinetypeTableRecord)tr.GetObject(ltr.LinetypeObjectId, OpenMode.ForRead);
                linetypeName = lrec.Name;
            }

            entityCounts.TryGetValue(ltr.Name, out var count);
            layers.Add(new LayerInfoDto
            {
                Name = ltr.Name,
                ColorIndex = ltr.Color.ColorIndex,
                Linetype = linetypeName,
                Lineweight = (int)ltr.LineWeight,
                IsOff = ltr.IsOff,
                IsFrozen = ltr.IsFrozen,
                IsLocked = ltr.IsLocked,
                IsPlottable = ltr.IsPlottable,
                IsXrefDependent = ltr.IsDependent || ltr.Name.Contains('|'),
                EntityCount = count
            });
        }

        tr.Commit();
        layers.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase));
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["layers"] = layers
        };
    }

    public static object ListBlocks(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var blocks = new List<BlockInfoDto>();

        using var tr = db.TransactionManager.StartTransaction();
        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);

        foreach (ObjectId bid in bt)
        {
            if (bid.IsErased) continue;
            var btr = (BlockTableRecord)tr.GetObject(bid, OpenMode.ForRead);
            ulong entCount = 0;
            var attrTags = new List<string>();
            var nested = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            foreach (ObjectId eid in btr)
            {
                if (eid.IsErased) continue;
                entCount++;
                var obj = tr.GetObject(eid, OpenMode.ForRead, false);
                if (obj is AttributeDefinition att)
                {
                    attrTags.Add(att.Tag);
                }
                else if (obj is BlockReference bref)
                {
                    nested.Add(bref.Name);
                }
            }

            ulong refCount = 0;
            try
            {
                refCount = (ulong)btr.GetBlockReferenceIds(true, false).Count;
            }
            catch
            {
                // Some special blocks may not enumerate references
            }

            blocks.Add(new BlockInfoDto
            {
                Name = btr.Name,
                Handle = btr.Handle.ToString(),
                IsAnonymous = btr.IsAnonymous,
                IsLayout = btr.IsLayout,
                IsFromXref = btr.IsFromExternalReference,
                IsDynamic = btr.IsDynamicBlock,
                EntityCount = entCount,
                ReferenceCount = refCount,
                AttributeTags = attrTags,
                NestedBlockNames = nested.OrderBy(n => n, StringComparer.OrdinalIgnoreCase).ToList()
            });
        }

        tr.Commit();
        blocks.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase));
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["blocks"] = blocks
        };
    }

    internal static DrawingInfoDto BuildDrawingInfo(DocumentRouter router, Document doc, bool isActive)
    {
        var db = doc.Database;
        router.HookDatabaseEvents(db);
        var rev = router.GetRevisionState(db);
        ulong msCount = 0, layerCount = 0, blockCount = 0;
        BoundingBox3DDto? extents = null;

        using (var tr = db.TransactionManager.StartTransaction())
        {
            var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
            var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForRead);
            foreach (ObjectId id in ms)
            {
                if (!id.IsErased) msCount++;
            }

            var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
            foreach (ObjectId id in lt)
            {
                if (!id.IsErased) layerCount++;
            }

            foreach (ObjectId id in bt)
            {
                if (!id.IsErased) blockCount++;
            }
            tr.Commit();
        }

        if (db.Extmin.X <= db.Extmax.X && db.Extmin.Y <= db.Extmax.Y)
        {
            extents = new BoundingBox3DDto
            {
                Min = ToDto(db.Extmin),
                Max = ToDto(db.Extmax)
            };
        }

        var ucsCs = new CoordinateSystemDto
        {
            Kind = db.Ucsorg.IsEqualTo(Point3d.Origin) &&
                   db.Ucsxdir.IsEqualTo(Vector3d.XAxis) &&
                   db.Ucsydir.IsEqualTo(Vector3d.YAxis)
                ? "wcs"
                : "ucs",
            Origin = ToDto(db.Ucsorg),
            XAxis = ToDto(db.Ucsxdir),
            YAxis = ToDto(db.Ucsydir),
            ZAxis = ToDto(db.Ucsxdir.CrossProduct(db.Ucsydir))
        };

        return new DrawingInfoDto
        {
            DrawingId = rev.DrawingId,
            DrawingToken = router.GetDrawingToken(db),
            Name = Path.GetFileName(doc.Name),
            Path = File.Exists(doc.Name) ? doc.Name : null,
            IsActive = isActive,
            IsReadOnly = doc.IsReadOnly,
            IsModified = Convert.ToInt32(AcadApp.GetSystemVariable("DBMOD")) != 0,
            Units = MapUnits(db.Insunits),
            ActiveSpace = db.TileMode ? "model_space" : "paper_space",
            ModelSpaceEntityCount = msCount,
            LayerCount = layerCount,
            BlockCount = blockCount,
            Extents = extents,
            Ucs = ucsCs,
            Revision = rev.Revision,
            FingerprintGuid = db.FingerprintGuid,
            VersionGuid = db.VersionGuid,
            UndoRecordingEnabled = db.UndoRecording
        };
    }

    internal static HashSet<string> CollectLockedLayerNames(Database db, Transaction tr)
    {
        var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        foreach (ObjectId lid in lt)
        {
            if (lid.IsErased) continue;
            var ltr = (LayerTableRecord)tr.GetObject(lid, OpenMode.ForRead);
            if (ltr.IsLocked) set.Add(ltr.Name);
        }
        return set;
    }

    internal static CadEntityDto SerializeEntity(
        Entity ent,
        Database hostDb,
        string drawingId,
        HashSet<string> lockedLayers,
        BoundingBox3DDto? precomputedBounds = null)
    {
        var handle = ent.Handle.ToString();
        bool isXref = ent.Database != hostDb || ent.Layer.Contains('|');
        if (ent is BlockReference br && br.BlockTableRecord.IsValid)
        {
            using var btr = br.BlockTableRecord.GetObject(OpenMode.ForRead) as BlockTableRecord;
            if (btr is { IsFromExternalReference: true })
            {
                isXref = true;
            }
        }

        object entityType = ent switch
        {
            Line => "line",
            Polyline => "polyline",
            Circle => "circle",
            Arc => "arc",
            Spline => "spline",
            BlockReference => "block_reference",
            DBText => "text",
            MText => "m_text",
            Dimension => "dimension",
            Hatch => "hatch",
            _ => new Dictionary<string, string> { ["other"] = ent.GetType().Name }
        };

        var geometry = BuildGeometryPayload(ent);

        return new CadEntityDto
        {
            Handle = handle,
            PersistentId = $"dwg:{hostDb.FingerprintGuid}:{handle}",
            EntityType = entityType,
            Layer = ent.Layer,
            ColorIndex = ent.ColorIndex,
            Linetype = ent.Linetype,
            Lineweight = (int)ent.LineWeight,
            Space = "model_space",
            IsFromXref = isXref,
            IsOnLockedLayer = lockedLayers.Contains(ent.Layer),
            Bounds = precomputedBounds ?? TryGetBounds(ent),
            Geometry = geometry
        };
    }

    private static int EstimateEntityJsonBytes(CadEntityDto dto)
    {
        // Fast conservative byte estimate without double-serializing every entity
        int baseBytes = 360 + dto.Layer.Length * 2;
        if (dto.Geometry.TryGetValue("vertices", out var vObj) && vObj is List<PolylineVertexDto> verts)
        {
            baseBytes += verts.Count * 96;
        }
        return baseBytes;
    }

    private static Dictionary<string, object?> BuildGeometryPayload(Entity ent)
    {
        switch (ent)
        {
            case Line line:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "line",
                    ["start"] = ToDto(line.StartPoint),
                    ["end"] = ToDto(line.EndPoint)
                };
            case Polyline pl:
            {
                var verts = new List<PolylineVertexDto>(pl.NumberOfVertices);
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var pt = pl.GetPoint2dAt(i);
                    verts.Add(new PolylineVertexDto
                    {
                        X = pt.X,
                        Y = pt.Y,
                        Bulge = pl.GetBulgeAt(i),
                        StartWidth = pl.GetStartWidthAt(i),
                        EndWidth = pl.GetEndWidthAt(i)
                    });
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "polyline",
                    ["vertices"] = verts,
                    ["closed"] = pl.Closed,
                    ["elevation"] = pl.Elevation
                };
            }
            case Circle c:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "circle",
                    ["center"] = ToDto(c.Center),
                    ["radius"] = c.Radius,
                    ["normal"] = ToDto(c.Normal)
                };
            case Arc a:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "arc",
                    ["center"] = ToDto(a.Center),
                    ["radius"] = a.Radius,
                    ["start_angle_rad"] = a.StartAngle,
                    ["end_angle_rad"] = a.EndAngle,
                    ["normal"] = ToDto(a.Normal)
                };
            case BlockReference br:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "block_reference",
                    ["block_name"] = br.Name,
                    ["insertion"] = ToDto(br.Position),
                    ["scale"] = new Point3DDto { X = br.ScaleFactors.X, Y = br.ScaleFactors.Y, Z = br.ScaleFactors.Z },
                    ["rotation_rad"] = br.Rotation
                };
            default:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "generic",
                    ["summary"] = ent.GetType().Name
                };
        }
    }

    internal static BoundingBox3DDto? TryGetBounds(Entity ent)
    {
        try
        {
            var ext = ent.GeometricExtents;
            return new BoundingBox3DDto
            {
                Min = ToDto(ext.MinPoint),
                Max = ToDto(ext.MaxPoint)
            };
        }
        catch
        {
            return null;
        }
    }

    internal static bool Intersects2D(BoundingBox3DDto a, BoundingBox3DDto b) =>
        a.Min.X <= b.Max.X && a.Max.X >= b.Min.X &&
        a.Min.Y <= b.Max.Y && a.Max.Y >= b.Min.Y;

    internal static bool TryParseHandle(string raw, out Handle handle)
    {
        if (long.TryParse(raw.Trim(), System.Globalization.NumberStyles.HexNumber, null, out var val) && val > 0)
        {
            handle = new Handle(val);
            return true;
        }
        handle = default;
        return false;
    }

    internal static Point3DDto ToDto(Point3d p) => new() { X = p.X, Y = p.Y, Z = p.Z };
    internal static Point3DDto ToDto(Vector3d v) => new() { X = v.X, Y = v.Y, Z = v.Z };

    private static string ClassifyEntityKindKey(Entity ent) => ent switch
    {
        Line => "line",
        Polyline => "polyline",
        Circle => "circle",
        Arc => "arc",
        Spline => "spline",
        BlockReference => "block_reference",
        DBText => "text",
        MText => "m_text",
        Dimension => "dimension",
        Hatch => "hatch",
        _ => ent.GetType().Name.ToLowerInvariant()
    };

    private static string MapUnits(UnitsValue insunits) => insunits switch
    {
        UnitsValue.Inches => "inches",
        UnitsValue.Feet => "feet",
        UnitsValue.Millimeters => "millimeters",
        UnitsValue.Centimeters => "centimeters",
        UnitsValue.Meters => "meters",
        _ => "unitless"
    };
}
