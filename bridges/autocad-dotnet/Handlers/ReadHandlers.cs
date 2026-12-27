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
            ["simulated"] = false,
            ["bridge_git_commit"] = BuildProvenance.GitCommit,
            ["bridge_git_tree_state"] = BuildProvenance.GitTreeState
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
                    entities.Add(SerializeEntity(ent, db, tr, drawingId, lockedLayers));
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
                entities.Add(SerializeEntity(ent, db, tr, drawingId, lockedLayers));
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
        bool expandBlocks = false;
        int maxBlockDepth = 3;
        int maxResponseBytes = 8 * 1024 * 1024; // Soft budget safely below 32 MiB hard frame cap

        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            if (paramsElem.TryGetProperty("expand_blocks", out var eb) && eb.ValueKind == JsonValueKind.True)
            {
                expandBlocks = true;
            }
            if (paramsElem.TryGetProperty("max_block_depth", out var mbd) && mbd.TryGetInt32(out var dVal))
            {
                maxBlockDepth = Math.Clamp(dVal, 1, 5);
            }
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
        bool isPaper = string.Equals(spaceFilter, "paper_space", StringComparison.OrdinalIgnoreCase);

        if (expandBlocks)
        {
            using var trExp = db.TransactionManager.StartTransaction();
            var lockedLayersExp = CollectLockedLayerNames(db, trExp);
            var revStateExp = router.GetRevisionState(db);
            var spaceIdsExp = GetOrBuildSpaceIds(revStateExp, db, trExp, isPaper, revStateExp.Revision);

            var allExpanded = new List<CadEntityDto>(Math.Min(spaceIdsExp.Length * 4, 4096));
            const int MaxExpandedSafetyCap = 25_000;

            for (int i = 0; i < spaceIdsExp.Length && allExpanded.Count < MaxExpandedSafetyCap; i++)
            {
                if ((i & 0xFF) == 0) ctx.ThrowIfCancelledOrExpired();
                var id = spaceIdsExp[i];
                if (id.IsErased) continue;
                if (trExp.GetObject(id, OpenMode.ForRead, false) is not Entity ent) continue;

                // Quick window cull at top-level before expanding large blocks
                if (window is not null)
                {
                    var topBounds = TryGetBounds(ent);
                    if (topBounds is not null && !Intersects2D(topBounds, window))
                        continue;
                }

                if (ent is BlockReference br && ent is not Table)
                {
                    ExpandBlockRecursive(
                        br,
                        Matrix3d.Identity,
                        new List<string>(),
                        new List<string>(),
                        1,
                        maxBlockDepth,
                        db,
                        trExp,
                        drawingId,
                        lockedLayersExp,
                        typeFilter,
                        layerFilter,
                        window,
                        allExpanded,
                        MaxExpandedSafetyCap,
                        ctx,
                        null);
                }
                else
                {
                    if (layerFilter is not null && !layerFilter.Contains(ent.Layer)) continue;
                    if (typeFilter is not null && !typeFilter.Contains(ClassifyEntityKindKey(ent))) continue;
                    var dto = SerializeEntity(ent, db, trExp, drawingId, lockedLayersExp, null);
                    if (window is not null && (dto.Bounds is null || !Intersects2D(dto.Bounds, window))) continue;
                    allExpanded.Add(dto);
                }
            }

            trExp.Commit();
            totalMatched = allExpanded.Count;
            for (int i = offset; i < allExpanded.Count && matched.Count < limit; i++)
            {
                var dto = allExpanded[i];
                int est = EstimateEntityJsonBytes(dto);
                if (matched.Count > 0 && estimatedBytes + est > maxResponseBytes)
                {
                    truncatedForFrameBudget = true;
                    break;
                }
                matched.Add(dto);
                estimatedBytes += est;
            }

            sw.Stop();
            ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
            bool hasMoreExp = offset + matched.Count < totalMatched;
            int? nextOffExp = hasMoreExp ? offset + matched.Count : null;
            return new Dictionary<string, object?>
            {
                ["drawing_token"] = router.GetDrawingToken(db),
                ["total_matched"] = totalMatched,
                ["returned_count"] = matched.Count,
                ["offset"] = offset,
                ["has_more"] = hasMoreExp,
                ["next_offset"] = nextOffExp,
                ["next_cursor"] = nextOffExp.HasValue ? $"idx:{nextOffExp.Value}" : null,
                ["truncated_for_frame_budget"] = truncatedForFrameBudget,
                ["filter"] = new Dictionary<string, object?>
                {
                    ["limit"] = limit,
                    ["offset"] = offset,
                    ["max_response_bytes"] = maxResponseBytes,
                    ["expand_blocks"] = true,
                    ["max_block_depth"] = maxBlockDepth
                },
                ["entities"] = matched
            };
        }

        // Build deterministic cache key for O(1) page 2..N cursor pagination within the same DB revision
        string queryKey = BuildQueryCacheKey(isPaper, typeFilter, layerFilter, window);

        using var tr = db.TransactionManager.StartTransaction();
        var lockedLayers = CollectLockedLayerNames(db, tr);
        var revState = router.GetRevisionState(db);
        ulong curRev = revState.Revision;

        ObjectId[] matchedIds;
        if (revState.LastQueryRevision == curRev &&
            string.Equals(revState.LastQueryKey, queryKey, StringComparison.Ordinal) &&
            revState.LastQueryMatchedIds is not null)
        {
            // O(1) cache hit for subsequent pages of the same revision!
            matchedIds = revState.LastQueryMatchedIds;
        }
        else
        {
            var spaceIds = GetOrBuildSpaceIds(revState, db, tr, isPaper, curRev);
            bool hasFilters = typeFilter is not null || layerFilter is not null || window is not null;
            if (!hasFilters)
            {
                matchedIds = spaceIds;
            }
            else
            {
                var filtered = new List<ObjectId>(Math.Min(spaceIds.Length, 4096));
                for (int i = 0; i < spaceIds.Length; i++)
                {
                    if ((i & 0x3FF) == 0) ctx.ThrowIfCancelledOrExpired();
                    var id = spaceIds[i];
                    if (id.IsErased) continue;
                    if (tr.GetObject(id, OpenMode.ForRead, false) is not Entity ent) continue;

                    if (layerFilter is not null && !layerFilter.Contains(ent.Layer))
                        continue;

                    if (typeFilter is not null && !typeFilter.Contains(ClassifyEntityKindKey(ent)))
                        continue;

                    if (window is not null)
                    {
                        var bounds = TryGetBounds(ent);
                        if (bounds is null || !Intersects2D(bounds, window))
                            continue;
                    }
                    filtered.Add(id);
                }
                matchedIds = filtered.ToArray();
            }

            revState.LastQueryRevision = curRev;
            revState.LastQueryKey = queryKey;
            revState.LastQueryMatchedIds = matchedIds;
        }

        totalMatched = matchedIds.Length;
        for (int i = offset; i < matchedIds.Length && matched.Count < limit; i++)
        {
            if (((i - offset) & 0x1FF) == 0) ctx.ThrowIfCancelledOrExpired();
            var id = matchedIds[i];
            if (id.IsErased) continue;
            if (tr.GetObject(id, OpenMode.ForRead, false) is not Entity ent) continue;

            var dto = SerializeEntity(ent, db, tr, drawingId, lockedLayers, null);
            int est = EstimateEntityJsonBytes(dto);
            if (matched.Count > 0 && estimatedBytes + est > maxResponseBytes)
            {
                truncatedForFrameBudget = true;
                break;
            }
            matched.Add(dto);
            estimatedBytes += est;
        }

        tr.Commit();
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        bool hasMore = offset + matched.Count < totalMatched;
        int? nextOffset = hasMore ? offset + matched.Count : null;
        string? nextCursor = nextOffset.HasValue ? $"idx:{nextOffset.Value}" : null;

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

    public static object InspectBlockDefinition(DocumentRouter router, JsonElement paramsElem, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var drawingId = router.GetRevisionState(db).DrawingId;

        string? blockName = null;
        string? blockRefHandle = null;
        int maxDepth = 3;
        int maxEntities = 2000;

        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            if (paramsElem.TryGetProperty("block_name", out var bn) && bn.ValueKind == JsonValueKind.String)
                blockName = bn.GetString()?.Trim();
            if (paramsElem.TryGetProperty("block_reference_handle", out var bh) && bh.ValueKind == JsonValueKind.String)
                blockRefHandle = bh.GetString()?.Trim();
            if (paramsElem.TryGetProperty("max_depth", out var md) && md.TryGetInt32(out var mdv))
                maxDepth = Math.Clamp(mdv, 1, 5);
            if (paramsElem.TryGetProperty("max_entities", out var me) && me.TryGetInt32(out var mev))
                maxEntities = Math.Clamp(mev, 1, 10000);
        }

        if (string.IsNullOrWhiteSpace(blockName) && string.IsNullOrWhiteSpace(blockRefHandle))
        {
            throw new BridgeException("INVALID_PARAMETERS", "inspect_block_definition requires either 'block_name' or 'block_reference_handle'.");
        }

        var entities = new List<CadEntityDto>();
        bool transformedToWcs = false;
        string resolvedName = blockName ?? string.Empty;

        using var tr = db.TransactionManager.StartTransaction();
        var lockedLayers = CollectLockedLayerNames(db, tr);

        if (!string.IsNullOrWhiteSpace(blockRefHandle))
        {
            if (!TryParseHandle(blockRefHandle, out var hVal) ||
                !db.TryGetObjectId(hVal, out var objId) ||
                objId.IsNull || objId.IsErased ||
                tr.GetObject(objId, OpenMode.ForRead, false) is not BlockReference br ||
                br is Table)
            {
                throw new BridgeException("HANDLE_NOT_FOUND", $"BlockReference handle '{blockRefHandle}' was not found.", handle: blockRefHandle);
            }

            resolvedName = br.Name;
            transformedToWcs = true;
            ExpandBlockRecursive(
                br,
                Matrix3d.Identity,
                new List<string>(),
                new List<string>(),
                1,
                maxDepth,
                db,
                tr,
                drawingId,
                lockedLayers,
                null,
                null,
                null,
                entities,
                maxEntities,
                ctx,
                null);
        }
        else
        {
            var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
            if (!bt.Has(resolvedName))
            {
                throw new BridgeException("HANDLE_NOT_FOUND", $"Block definition '{resolvedName}' was not found.");
            }
            var btr = (BlockTableRecord)tr.GetObject(bt[resolvedName], OpenMode.ForRead);
            ExpandBlockTableRecord(
                btr,
                Matrix3d.Identity,
                new List<string> { btr.Handle.ToString() },
                new List<string> { btr.Name },
                1,
                maxDepth,
                db,
                tr,
                drawingId,
                lockedLayers,
                null,
                null,
                null,
                entities,
                maxEntities,
                ctx,
                null);
        }

        tr.Commit();
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["block_name"] = resolvedName,
            ["block_reference_handle"] = blockRefHandle,
            ["transformed_to_wcs"] = transformedToWcs,
            ["returned_count"] = entities.Count,
            ["truncated"] = entities.Count >= maxEntities,
            ["entities"] = entities
        };
    }

    public static object ListLayouts(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var activeLayout = LayoutManager.Current.CurrentLayout;
        var layouts = new List<LayoutInfoDto>();

        using var tr = db.TransactionManager.StartTransaction();
        var layoutDict = (DBDictionary)tr.GetObject(db.LayoutDictionaryId, OpenMode.ForRead);
        foreach (DBDictionaryEntry entry in layoutDict)
        {
            if (tr.GetObject(entry.Value, OpenMode.ForRead, false) is not Layout layout) continue;
            ulong entCount = 0;
            var viewports = new List<ViewportInfoDto>();
            if (!layout.BlockTableRecordId.IsNull)
            {
                var paperSpaceVpId = ObjectId.Null;
                if (!layout.ModelType)
                {
                    var vpIds = layout.GetViewports();
                    if (vpIds.Count > 0) paperSpaceVpId = vpIds[0];
                }

                var btr = (BlockTableRecord)tr.GetObject(layout.BlockTableRecordId, OpenMode.ForRead);
                foreach (ObjectId eid in btr)
                {
                    if (eid.IsErased) continue;
                    entCount++;
                    if (!layout.ModelType
                        && eid != paperSpaceVpId
                        && tr.GetObject(eid, OpenMode.ForRead, false) is Viewport vp
                        && vp.Number != 1)
                    {
                        viewports.Add(new ViewportInfoDto
                        {
                            Handle = vp.Handle.ToString(),
                            Number = vp.Number,
                            Center = ToDto(vp.CenterPoint),
                            Width = vp.Width,
                            Height = vp.Height,
                            ViewCenter = new Point3DDto { X = vp.ViewCenter.X, Y = vp.ViewCenter.Y, Z = 0.0 },
                            ViewHeight = vp.ViewHeight,
                            CustomScale = vp.CustomScale,
                            Locked = vp.Locked
                        });
                    }
                }
            }

            layouts.Add(new LayoutInfoDto
            {
                Name = layout.LayoutName,
                IsModelSpace = layout.ModelType,
                IsActive = string.Equals(layout.LayoutName, activeLayout, StringComparison.OrdinalIgnoreCase),
                TabOrder = layout.TabOrder,
                EntityCount = entCount,
                Viewports = viewports
            });
        }
        tr.Commit();
        layouts.Sort((a, b) => a.TabOrder.CompareTo(b.TabOrder));
        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new Dictionary<string, object?>
        {
            ["drawing_token"] = router.GetDrawingToken(db),
            ["layouts"] = layouts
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

    internal const string KtsDataIdKey = "KTS_DATA_ID";

    internal static string? TryReadKtsObjectId(Entity ent, Transaction tr)
    {
        if (ent.ExtensionDictionary.IsNull) return null;
        try
        {
            if (tr.GetObject(ent.ExtensionDictionary, OpenMode.ForRead, false) is DBDictionary extDict &&
                extDict.Contains(KtsDataIdKey))
            {
                var recId = extDict.GetAt(KtsDataIdKey);
                if (tr.GetObject(recId, OpenMode.ForRead, false) is Xrecord xrec && xrec.Data is not null)
                {
                    foreach (TypedValue tv in xrec.Data)
                    {
                        if (tv.Value is string s && !string.IsNullOrWhiteSpace(s))
                            return s;
                    }
                }
            }
        }
        catch { /* ignore malformed extension dictionary */ }
        return null;
    }

    private static ObjectId[] GetOrBuildSpaceIds(
        RevisionState revState,
        Database db,
        Transaction tr,
        bool isPaper,
        ulong curRev)
    {
        if (!isPaper && revState.CachedModelSpaceRevision == curRev && revState.CachedModelSpaceIds is not null)
            return revState.CachedModelSpaceIds;
        if (isPaper && revState.CachedPaperSpaceRevision == curRev && revState.CachedPaperSpaceIds is not null)
            return revState.CachedPaperSpaceIds;

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        var btr = (BlockTableRecord)tr.GetObject(
            bt[isPaper ? BlockTableRecord.PaperSpace : BlockTableRecord.ModelSpace],
            OpenMode.ForRead);

        var list = new List<ObjectId>(1024);
        foreach (ObjectId id in btr)
        {
            if (!id.IsErased) list.Add(id);
        }
        var arr = list.ToArray();
        if (!isPaper)
        {
            revState.CachedModelSpaceRevision = curRev;
            revState.CachedModelSpaceIds = arr;
        }
        else
        {
            revState.CachedPaperSpaceRevision = curRev;
            revState.CachedPaperSpaceIds = arr;
        }
        return arr;
    }

    private static string BuildQueryCacheKey(
        bool isPaper,
        HashSet<string>? types,
        HashSet<string>? layers,
        BoundingBox3DDto? window)
    {
        var tPart = types is null ? "*" : string.Join(",", types.OrderBy(s => s, StringComparer.OrdinalIgnoreCase));
        var lPart = layers is null ? "*" : string.Join(",", layers.OrderBy(s => s, StringComparer.OrdinalIgnoreCase));
        var wPart = window is null ? "*" : $"{window.Min.X:R},{window.Min.Y:R},{window.Max.X:R},{window.Max.Y:R}";
        return $"{(isPaper ? "P" : "M")}|{tPart}|{lPart}|{wPart}";
    }

    internal static CadEntityDto SerializeEntity(
        Entity ent,
        Database hostDb,
        Transaction tr,
        string drawingId,
        HashSet<string> lockedLayers,
        BoundingBox3DDto? precomputedBounds = null)
    {
        var handle = ent.Handle.ToString();
        var ktsId = TryReadKtsObjectId(ent, tr);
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
            Table => "table",           // MUST precede BlockReference (Table inherits BlockReference!)
            BlockReference => "block_reference",
            DBText => "text",
            MText => "m_text",
            Dimension => "dimension",
            Hatch => "hatch",
            Ellipse => "ellipse",
            Leader => "leader",
            MLeader => "m_leader",
            Solid => "solid",
            _ => new Dictionary<string, string> { ["other"] = ent.GetType().Name }
        };

        var geometry = BuildGeometryPayload(ent, tr, Matrix3d.Identity);
        var bounds = precomputedBounds ?? TryComputeFastBounds(ent, Matrix3d.Identity) ?? TryGetBounds(ent);

        return new CadEntityDto
        {
            Handle = handle,
            PersistentId = ktsId is not null ? $"kts:{ktsId}" : $"dwg:{hostDb.FingerprintGuid}:{handle}",
            KtsObjectId = ktsId,
            EntityType = entityType,
            Layer = ent.Layer,
            ColorIndex = ent.ColorIndex,
            Linetype = ent.Linetype,
            Lineweight = (int)ent.LineWeight,
            Space = "model_space",
            IsFromXref = isXref,
            IsOnLockedLayer = lockedLayers.Contains(ent.Layer),
            Bounds = bounds,
            Geometry = geometry
        };
    }

    private static void ExpandBlockRecursive(
        BlockReference br,
        Matrix3d parentTransform,
        IReadOnlyList<string> parentInstancePath,
        IReadOnlyList<string> parentBlockNamePath,
        int depth,
        int maxDepth,
        Database hostDb,
        Transaction tr,
        string drawingId,
        HashSet<string> lockedLayers,
        HashSet<string>? typeFilter,
        HashSet<string>? layerFilter,
        BoundingBox3DDto? window,
        List<CadEntityDto> output,
        int maxCap,
        RequestExecutionContext ctx,
        string? inheritLayer0)
    {
        if (depth > maxDepth || output.Count >= maxCap) return;
        if (!br.BlockTableRecord.IsValid || br.BlockTableRecord.IsErased) return;
        if (tr.GetObject(br.BlockTableRecord, OpenMode.ForRead, false) is not BlockTableRecord btr) return;

        var composed = parentTransform * br.BlockTransform;
        var nextInstancePath = new List<string>(parentInstancePath.Count + 1);
        nextInstancePath.AddRange(parentInstancePath);
        nextInstancePath.Add(br.Handle.ToString());

        var nextBlockNamePath = new List<string>(parentBlockNamePath.Count + 1);
        nextBlockNamePath.AddRange(parentBlockNamePath);
        nextBlockNamePath.Add(br.Name);

        var nextInheritLayer0 = (string.Equals(br.Layer, "0", StringComparison.Ordinal) && !string.IsNullOrEmpty(inheritLayer0))
            ? inheritLayer0
            : br.Layer;

        ExpandBlockTableRecord(
            btr,
            composed,
            nextInstancePath,
            nextBlockNamePath,
            depth,
            maxDepth,
            hostDb,
            tr,
            drawingId,
            lockedLayers,
            typeFilter,
            layerFilter,
            window,
            output,
            maxCap,
            ctx,
            nextInheritLayer0);
    }

    private static void ExpandBlockTableRecord(
        BlockTableRecord btr,
        Matrix3d xf,
        IReadOnlyList<string> instancePath,
        IReadOnlyList<string> blockNamePath,
        int depth,
        int maxDepth,
        Database hostDb,
        Transaction tr,
        string drawingId,
        HashSet<string> lockedLayers,
        HashSet<string>? typeFilter,
        HashSet<string>? layerFilter,
        BoundingBox3DDto? window,
        List<CadEntityDto> output,
        int maxCap,
        RequestExecutionContext ctx,
        string? inheritLayer0 = null)
    {
        var pathKey = string.Join("/", instancePath);
        var immediateParentHandle = instancePath.Count > 0 ? instancePath[instancePath.Count - 1] : btr.Handle.ToString();
        var immediateParentName = blockNamePath.Count > 0 ? blockNamePath[blockNamePath.Count - 1] : btr.Name;

        int i = 0;
        foreach (ObjectId eid in btr)
        {
            if (output.Count >= maxCap) break;
            if ((i++ & 0xFF) == 0) ctx.ThrowIfCancelledOrExpired();
            if (eid.IsErased) continue;
            if (tr.GetObject(eid, OpenMode.ForRead, false) is not Entity child || child.IsErased) continue;
            if (!child.Visible) continue;
            if (child is AttributeDefinition) continue; // Skip uninstantiated template ATTDEFs

            if (child is BlockReference nestedBr && child is not Table)
            {
                if (depth < maxDepth)
                {
                    ExpandBlockRecursive(
                        nestedBr,
                        xf,
                        instancePath,
                        blockNamePath,
                        depth + 1,
                        maxDepth,
                        hostDb,
                        tr,
                        drawingId,
                        lockedLayers,
                        typeFilter,
                        layerFilter,
                        window,
                        output,
                        maxCap,
                        ctx,
                        inheritLayer0);
                }
                continue;
            }

            // Layer "0" inside a block inherits the inserting BlockReference's layer (standard AutoCAD ByBlock/0 rule)
            var effectiveLayer = (string.Equals(child.Layer, "0", StringComparison.Ordinal) && !string.IsNullOrEmpty(inheritLayer0))
                ? inheritLayer0!
                : child.Layer;

            if (layerFilter is not null && !layerFilter.Contains(effectiveLayer)) continue;
            var kindKey = ClassifyEntityKindKey(child);
            if (typeFilter is not null && !typeFilter.Contains(kindKey)) continue;

            var geom = BuildGeometryPayload(child, tr, xf);
            var bounds = TryComputeFastBounds(child, xf) ?? TransformBounds(TryGetBounds(child), xf);
            if (window is not null && (bounds is null || !Intersects2D(bounds, window))) continue;

            object entityType = child switch
            {
                Line => "line",
                Polyline => "polyline",
                Circle => "circle",
                Arc => "arc",
                Spline => "spline",
                Table => "table",
                DBText => "text",
                MText => "m_text",
                Dimension => "dimension",
                Hatch => "hatch",
                Ellipse => "ellipse",
                Leader => "leader",
                MLeader => "m_leader",
                Solid => "solid",
                _ => new Dictionary<string, string> { ["other"] = child.GetType().Name }
            };

            var childHandle = child.Handle.ToString();
            output.Add(new CadEntityDto
            {
                Handle = $"{pathKey}:{childHandle}",
                PersistentId = $"dwg:{hostDb.FingerprintGuid}:{pathKey}:{childHandle}",
                SourceEntityHandle = childHandle,
                EntityType = entityType,
                Layer = effectiveLayer,
                ColorIndex = child.ColorIndex,
                Linetype = child.Linetype,
                Lineweight = (int)child.LineWeight,
                Space = "model_space",
                IsFromXref = btr.IsFromExternalReference || effectiveLayer.Contains('|'),
                IsOnLockedLayer = lockedLayers.Contains(effectiveLayer),
                Bounds = bounds,
                Geometry = geom,
                ParentBlockHandle = immediateParentHandle,
                ParentBlockName = immediateParentName,
                BlockInstancePath = new List<string>(instancePath),
                BlockNamePath = new List<string>(blockNamePath),
                BlockDepth = depth
            });
        }
    }

    private static BoundingBox3DDto? TransformBounds(BoundingBox3DDto? b, Matrix3d xf)
    {
        if (b is null) return null;
        if (xf == Matrix3d.Identity) return b;
        var corners = new[]
        {
            new Point3d(b.Min.X, b.Min.Y, b.Min.Z).TransformBy(xf),
            new Point3d(b.Max.X, b.Min.Y, b.Min.Z).TransformBy(xf),
            new Point3d(b.Max.X, b.Max.Y, b.Min.Z).TransformBy(xf),
            new Point3d(b.Min.X, b.Max.Y, b.Min.Z).TransformBy(xf),
            new Point3d(b.Min.X, b.Min.Y, b.Max.Z).TransformBy(xf),
            new Point3d(b.Max.X, b.Max.Y, b.Max.Z).TransformBy(xf)
        };
        return BoundsFromPoints(corners);
    }

    private static BoundingBox3DDto? BoundsFromPoints(IEnumerable<Point3d> pts)
    {
        double minX = double.PositiveInfinity, minY = double.PositiveInfinity, minZ = double.PositiveInfinity;
        double maxX = double.NegativeInfinity, maxY = double.NegativeInfinity, maxZ = double.NegativeInfinity;
        bool any = false;
        foreach (var p in pts)
        {
            if (!double.IsFinite(p.X) || !double.IsFinite(p.Y) || !double.IsFinite(p.Z)) continue;
            any = true;
            if (p.X < minX) minX = p.X; if (p.X > maxX) maxX = p.X;
            if (p.Y < minY) minY = p.Y; if (p.Y > maxY) maxY = p.Y;
            if (p.Z < minZ) minZ = p.Z; if (p.Z > maxZ) maxZ = p.Z;
        }
        return any
            ? new BoundingBox3DDto
            {
                Min = new Point3DDto { X = minX, Y = minY, Z = minZ },
                Max = new Point3DDto { X = maxX, Y = maxY, Z = maxZ }
            }
            : null;
    }

    private static BoundingBox3DDto? TryComputeFastBounds(Entity ent, Matrix3d xf)
    {
        bool isId = xf == Matrix3d.Identity;
        switch (ent)
        {
            case Line l:
            {
                var p1 = isId ? l.StartPoint : l.StartPoint.TransformBy(xf);
                var p2 = isId ? l.EndPoint : l.EndPoint.TransformBy(xf);
                return BoundsFromPoints(new[] { p1, p2 });
            }
            case Circle c:
            {
                var norm = isId ? c.Normal : c.Normal.TransformBy(xf).GetNormal();
                if (Math.Abs(norm.Z) < 0.999999) return null; // Tilted 3D circle: use AutoCAD GeometricExtents
                var ctr = isId ? c.Center : c.Center.TransformBy(xf);
                double r = c.Radius * UniformScaleApprox(xf);
                return new BoundingBox3DDto
                {
                    Min = new Point3DDto { X = ctr.X - r, Y = ctr.Y - r, Z = ctr.Z },
                    Max = new Point3DDto { X = ctr.X + r, Y = ctr.Y + r, Z = ctr.Z }
                };
            }
            case Arc a:
            {
                var norm = isId ? a.Normal : a.Normal.TransformBy(xf).GetNormal();
                if (norm.Z < 0.999999) return null; // Flipped/tilted 3D arc: use AutoCAD GeometricExtents
                var ctr = isId ? a.Center : a.Center.TransformBy(xf);
                double r = a.Radius * UniformScaleApprox(xf);
                var pts = new List<Point3d>(9);
                double sweep = a.EndAngle - a.StartAngle;
                if (sweep <= 0) sweep += Math.PI * 2.0;
                for (int k = 0; k <= 8; k++)
                {
                    double ang = a.StartAngle + sweep * (k / 8.0);
                    var localPt = new Point3d(a.Center.X + a.Radius * Math.Cos(ang), a.Center.Y + a.Radius * Math.Sin(ang), a.Center.Z);
                    pts.Add(isId ? localPt : localPt.TransformBy(xf));
                }
                return BoundsFromPoints(pts);
            }
            case Polyline pl when pl.NumberOfVertices > 0:
            {
                var pts = new List<Point3d>(pl.NumberOfVertices);
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var p = pl.GetPoint3dAt(i);
                    pts.Add(isId ? p : p.TransformBy(xf));
                }
                return BoundsFromPoints(pts);
            }
            case Solid sol:
            {
                var pts = new List<Point3d>(4);
                for (short i = 0; i < 4; i++)
                {
                    var p = sol.GetPointAt(i);
                    pts.Add(isId ? p : p.TransformBy(xf));
                }
                return BoundsFromPoints(pts);
            }
            case Ellipse el:
            {
                var ctr = isId ? el.Center : el.Center.TransformBy(xf);
                var maj = isId ? el.MajorAxis : el.MajorAxis.TransformBy(xf);
                var norm = isId ? el.Normal : el.Normal.TransformBy(xf).GetNormal();
                double sign = norm.Z < 0.0 ? -1.0 : 1.0;
                double ratio = Math.Abs(el.RadiusRatio);
                double minX = -maj.Y * ratio * sign;
                double minY = maj.X * ratio * sign;
                double hx = Math.Sqrt(maj.X * maj.X + minX * minX);
                double hy = Math.Sqrt(maj.Y * maj.Y + minY * minY);
                return new BoundingBox3DDto
                {
                    Min = new Point3DDto { X = ctr.X - hx, Y = ctr.Y - hy, Z = ctr.Z },
                    Max = new Point3DDto { X = ctr.X + hx, Y = ctr.Y + hy, Z = ctr.Z }
                };
            }
            case Leader ldr when ldr.NumVertices > 0:
            {
                var pts = new List<Point3d>(ldr.NumVertices);
                for (int i = 0; i < ldr.NumVertices; i++)
                {
                    var p = ldr.VertexAt(i);
                    pts.Add(isId ? p : p.TransformBy(xf));
                }
                return BoundsFromPoints(pts);
            }
            case DBText txt:
            {
                var p = isId ? txt.Position : txt.Position.TransformBy(xf);
                double h = Math.Max(1.0, txt.Height * UniformScaleApprox(xf));
                return new BoundingBox3DDto
                {
                    Min = new Point3DDto { X = p.X, Y = p.Y, Z = p.Z },
                    Max = new Point3DDto { X = p.X + h * Math.Max(1, (txt.TextString ?? "").Length * 0.6), Y = p.Y + h, Z = p.Z }
                };
            }
            case MText mt:
            {
                var p = isId ? mt.Location : mt.Location.TransformBy(xf);
                double h = Math.Max(1.0, mt.TextHeight * UniformScaleApprox(xf));
                double w = Math.Max(h, mt.ActualWidth * UniformScaleApprox(xf));
                double ah = Math.Max(h, mt.ActualHeight * UniformScaleApprox(xf));
                return new BoundingBox3DDto
                {
                    Min = new Point3DDto { X = p.X, Y = p.Y - ah, Z = p.Z },
                    Max = new Point3DDto { X = p.X + w, Y = p.Y + h, Z = p.Z }
                };
            }
            default:
                return null;
        }
    }

    private static double UniformScaleApprox(Matrix3d xf)
    {
        if (xf == Matrix3d.Identity) return 1.0;
        var sx = Vector3d.XAxis.TransformBy(xf).Length;
        var sy = Vector3d.YAxis.TransformBy(xf).Length;
        return Math.Max(1e-9, Math.Max(sx, sy));
    }

    private static bool IsMirrored2D(Matrix3d xf)
    {
        if (xf == Matrix3d.Identity) return false;
        var ex = Vector3d.XAxis.TransformBy(xf);
        var ey = Vector3d.YAxis.TransformBy(xf);
        return (ex.X * ey.Y - ex.Y * ey.X) < 0.0;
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

    private static Dictionary<string, object?> BuildGeometryPayload(Entity ent, Transaction tr, Matrix3d xf)
    {
        bool isId = xf == Matrix3d.Identity;
        switch (ent)
        {
            case Line line:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "line",
                    ["start"] = ToDto(isId ? line.StartPoint : line.StartPoint.TransformBy(xf)),
                    ["end"] = ToDto(isId ? line.EndPoint : line.EndPoint.TransformBy(xf))
                };
            case Polyline pl:
            {
                var verts = new List<PolylineVertexDto>(pl.NumberOfVertices);
                double elev = pl.Elevation;
                bool flipBulge = !isId && IsMirrored2D(xf);
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    if (isId)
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
                    else
                    {
                        var pt3 = pl.GetPoint3dAt(i).TransformBy(xf);
                        if (i == 0) elev = pt3.Z;
                        double b = pl.GetBulgeAt(i);
                        verts.Add(new PolylineVertexDto
                        {
                            X = pt3.X,
                            Y = pt3.Y,
                            Bulge = flipBulge ? -b : b,
                            StartWidth = pl.GetStartWidthAt(i),
                            EndWidth = pl.GetEndWidthAt(i)
                        });
                    }
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "polyline",
                    ["vertices"] = verts,
                    ["closed"] = pl.Closed,
                    ["elevation"] = elev
                };
            }
            case Circle c:
            {
                var ctr = isId ? c.Center : c.Center.TransformBy(xf);
                double rad = c.Radius * UniformScaleApprox(xf);
                var norm = isId ? c.Normal : c.Normal.TransformBy(xf).GetNormal();
                return new Dictionary<string, object?>
                {
                    ["kind"] = "circle",
                    ["center"] = ToDto(ctr),
                    ["radius"] = rad,
                    ["normal"] = ToDto(norm)
                };
            }
            case Arc a:
            {
                var ctr = isId ? a.Center : a.Center.TransformBy(xf);
                double rad = a.Radius * UniformScaleApprox(xf);
                double sa = a.StartAngle;
                double ea = a.EndAngle;
                if (!isId)
                {
                    var vS = new Vector3d(Math.Cos(sa), Math.Sin(sa), 0.0).TransformBy(xf);
                    var vE = new Vector3d(Math.Cos(ea), Math.Sin(ea), 0.0).TransformBy(xf);
                    sa = Math.Atan2(vS.Y, vS.X);
                    ea = Math.Atan2(vE.Y, vE.X);
                    if (IsMirrored2D(xf)) (sa, ea) = (ea, sa);
                }
                var norm = isId ? a.Normal : a.Normal.TransformBy(xf).GetNormal();
                return new Dictionary<string, object?>
                {
                    ["kind"] = "arc",
                    ["center"] = ToDto(ctr),
                    ["radius"] = rad,
                    ["start_angle_rad"] = sa,
                    ["end_angle_rad"] = ea,
                    ["normal"] = ToDto(norm)
                };
            }
            case Ellipse el:
            {
                var ctr = isId ? el.Center : el.Center.TransformBy(xf);
                var maj = isId ? el.MajorAxis : el.MajorAxis.TransformBy(xf);
                var norm = isId ? el.Normal : el.Normal.TransformBy(xf).GetNormal();
                return new Dictionary<string, object?>
                {
                    ["kind"] = "ellipse",
                    ["center"] = ToDto(ctr),
                    ["major_axis"] = ToDto(maj),
                    ["radius_ratio"] = el.RadiusRatio,
                    ["start_angle_rad"] = el.StartAngle,
                    ["end_angle_rad"] = el.EndAngle,
                    ["normal"] = ToDto(norm)
                };
            }
            case Spline sp:
            {
                var ctrl = new List<Point3DDto>();
                int nc = Math.Min(sp.NumControlPoints, 512);
                for (int i = 0; i < nc; i++)
                {
                    var p = sp.GetControlPointAt(i);
                    ctrl.Add(ToDto(isId ? p : p.TransformBy(xf)));
                }
                var fit = new List<Point3DDto>();
                int nf = Math.Min(sp.NumFitPoints, 512);
                for (int i = 0; i < nf; i++)
                {
                    var p = sp.GetFitPointAt(i);
                    fit.Add(ToDto(isId ? p : p.TransformBy(xf)));
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "spline",
                    ["degree"] = sp.Degree,
                    ["closed"] = sp.Closed,
                    ["control_points"] = ctrl,
                    ["fit_points"] = fit
                };
            }
            case DBText txt:
            {
                var pos = isId ? txt.Position : txt.Position.TransformBy(xf);
                double rot = txt.Rotation;
                if (!isId)
                {
                    var dir = new Vector3d(Math.Cos(rot), Math.Sin(rot), 0.0).TransformBy(xf);
                    rot = Math.Atan2(dir.Y, dir.X);
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "text",
                    ["content"] = txt.TextString ?? string.Empty,
                    ["position"] = ToDto(pos),
                    ["height"] = txt.Height * UniformScaleApprox(xf),
                    ["rotation_rad"] = rot
                };
            }
            case MText mtxt:
            {
                var pos = isId ? mtxt.Location : mtxt.Location.TransformBy(xf);
                double rot = mtxt.Rotation;
                if (!isId)
                {
                    var dir = new Vector3d(Math.Cos(rot), Math.Sin(rot), 0.0).TransformBy(xf);
                    rot = Math.Atan2(dir.Y, dir.X);
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "text",
                    ["content"] = mtxt.Text ?? string.Empty,
                    ["position"] = ToDto(pos),
                    ["height"] = mtxt.TextHeight * UniformScaleApprox(xf),
                    ["rotation_rad"] = rot
                };
            }
            case Leader ldr:
            {
                var verts = new List<Point3DDto>(ldr.NumVertices);
                for (int i = 0; i < ldr.NumVertices; i++)
                {
                    var p = ldr.VertexAt(i);
                    verts.Add(ToDto(isId ? p : p.TransformBy(xf)));
                }
                string? annoText = null;
                try
                {
                    if (!ldr.Annotation.IsNull && !ldr.Annotation.IsErased)
                    {
                        var anno = tr.GetObject(ldr.Annotation, OpenMode.ForRead, false);
                        if (anno is MText amt) annoText = amt.Text;
                        else if (anno is DBText adt) annoText = adt.TextString;
                    }
                }
                catch { }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "leader",
                    ["vertices"] = verts,
                    ["annotation_text"] = annoText
                };
            }
            case MLeader mldr:
            {
                string text = string.Empty;
                Point3DDto? textPos = null;
                try
                {
                    if (mldr.ContentType == ContentType.MTextContent && mldr.MText is { } mt)
                    {
                        text = mt.Text ?? string.Empty;
                        var p = isId ? mt.Location : mt.Location.TransformBy(xf);
                        textPos = ToDto(p);
                    }
                }
                catch { }
                var lines = new List<List<Point3DDto>>();
                try
                {
                    for (int li = 0; li < mldr.LeaderCount; li++)
                    {
                        var lLines = mldr.GetLeaderLineIndexes(li);
                        foreach (int lli in lLines)
                        {
                            int vc = mldr.VerticesCount(lli);
                            var seg = new List<Point3DDto>(vc);
                            for (int vi = 0; vi < vc; vi++)
                            {
                                var p = mldr.GetVertex(lli, vi);
                                seg.Add(ToDto(isId ? p : p.TransformBy(xf)));
                            }
                            if (seg.Count > 0) lines.Add(seg);
                        }
                    }
                }
                catch { }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "m_leader",
                    ["text"] = text,
                    ["text_position"] = textPos,
                    ["leader_lines"] = lines
                };
            }
            case Solid sol:
            {
                var verts = new List<Point3DDto>(4);
                for (short i = 0; i < 4; i++)
                {
                    var p = sol.GetPointAt(i);
                    verts.Add(ToDto(isId ? p : p.TransformBy(xf)));
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "solid",
                    ["vertices"] = verts
                };
            }
            case Table tbl:
            {
                int rows = Math.Min(tbl.Rows.Count, 200);
                int cols = Math.Min(tbl.Columns.Count, 30);
                var cells = new List<List<string>>(rows);
                for (int r = 0; r < rows; r++)
                {
                    var row = new List<string>(cols);
                    for (int cIdx = 0; cIdx < cols; cIdx++)
                    {
                        string val = string.Empty;
                        try { val = tbl.Cells[r, cIdx].TextString ?? string.Empty; } catch { }
                        row.Add(val);
                    }
                    cells.Add(row);
                }
                var pos = isId ? tbl.Position : tbl.Position.TransformBy(xf);
                return new Dictionary<string, object?>
                {
                    ["kind"] = "table",
                    ["position"] = ToDto(pos),
                    ["rows"] = tbl.Rows.Count,
                    ["columns"] = tbl.Columns.Count,
                    ["cells"] = cells
                };
            }
            case Hatch hatch:
            {
                double? area = null;
                try { area = hatch.Area * UniformScaleApprox(xf) * UniformScaleApprox(xf); } catch { /* self-intersecting hatch */ }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "hatch",
                    ["pattern_name"] = hatch.PatternName ?? string.Empty,
                    ["area"] = area,
                    ["loop_count"] = hatch.NumberOfLoops
                };
            }
            case Dimension dim:
            {
                double? meas = null;
                try { meas = dim.Measurement; } catch { }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "dimension",
                    ["measurement"] = meas,
                    ["text_override"] = string.IsNullOrEmpty(dim.DimensionText) ? null : dim.DimensionText,
                    ["dim_type"] = dim.GetType().Name
                };
            }
            case BlockReference br:
                return new Dictionary<string, object?>
                {
                    ["kind"] = "block_reference",
                    ["block_name"] = br.Name,
                    ["insertion"] = ToDto(isId ? br.Position : br.Position.TransformBy(xf)),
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
        Table => "table",
        BlockReference => "block_reference",
        DBText => "text",
        MText => "m_text",
        Dimension => "dimension",
        Hatch => "hatch",
        Ellipse => "ellipse",
        Leader => "leader",
        MLeader => "m_leader",
        Solid => "solid",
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
