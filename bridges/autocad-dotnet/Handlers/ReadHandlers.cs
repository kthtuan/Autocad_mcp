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
            ["capabilities"] = DocumentRouter.Capabilities,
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
            bool hitSafetyCap = false;

            for (int i = 0; i < spaceIdsExp.Length; i++)
            {
                if (allExpanded.Count >= MaxExpandedSafetyCap)
                {
                    hitSafetyCap = true;
                    break;
                }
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
                ["truncated_by_safety_cap"] = hitSafetyCap || allExpanded.Count >= MaxExpandedSafetyCap,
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
        var modelSpaceId = bt[BlockTableRecord.ModelSpace];
        var lockedLayers = CollectLockedLayerNames(db, tr);

        // Pass 1: collect metadata and exact direct BlockReference ownership (ModelSpace / PaperSpace Layout / Nested BTR)
        var rawRecords = new List<(
            ObjectId BtrId,
            string Name,
            string Handle,
            bool IsAnonymous,
            bool IsLayout,
            bool IsFromXref,
            bool IsOverlayXref,
            bool IsDynamic,
            string? Description,
            ulong EntityCount,
            List<string> AttrTags,
            List<string> NestedNames)>();
        var msRefCounts = new Dictionary<ObjectId, ulong>();
        var layoutRefCounts = new Dictionary<ObjectId, ulong>();
        var nestedParentsByChild = new Dictionary<ObjectId, List<ObjectId>>();
        var lockedRefHandlesByBtr = new Dictionary<ObjectId, List<string>>();

        foreach (ObjectId bid in bt)
        {
            if (bid.IsErased) continue;
            var btr = (BlockTableRecord)tr.GetObject(bid, OpenMode.ForRead);
            ulong entCount = 0;
            var attrTags = new List<string>();
            var nested = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            bool ownerIsModel = (bid == modelSpaceId);
            bool ownerIsPaperLayout = (!ownerIsModel && btr.IsLayout);

            foreach (ObjectId eid in btr)
            {
                if (eid.IsErased) continue;
                entCount++;
                var obj = tr.GetObject(eid, OpenMode.ForRead, false);
                if (obj is AttributeDefinition att)
                {
                    attrTags.Add(att.Tag);
                }
                else if (obj is BlockReference bref && !(obj is Table))
                {
                    var targetBtrId = bref.DynamicBlockTableRecord.IsValid && !bref.DynamicBlockTableRecord.IsErased
                        ? bref.DynamicBlockTableRecord
                        : bref.BlockTableRecord;
                    nested.Add(bref.Name);
                    if (targetBtrId.IsValid && !targetBtrId.IsErased)
                    {
                        if (lockedLayers.Contains(bref.Layer))
                        {
                            if (!lockedRefHandlesByBtr.TryGetValue(targetBtrId, out var lhList))
                            {
                                lhList = new List<string>();
                                lockedRefHandlesByBtr[targetBtrId] = lhList;
                            }
                            lhList.Add(bref.Handle.ToString());
                        }
                        if (ownerIsModel)
                        {
                            msRefCounts[targetBtrId] = msRefCounts.GetValueOrDefault(targetBtrId) + 1;
                        }
                        else if (ownerIsPaperLayout)
                        {
                            layoutRefCounts[targetBtrId] = layoutRefCounts.GetValueOrDefault(targetBtrId) + 1;
                        }
                        else if (!btr.IsFromExternalReference && !btr.IsFromOverlayReference)
                        {
                            if (!nestedParentsByChild.TryGetValue(targetBtrId, out var parents))
                            {
                                parents = new List<ObjectId>();
                                nestedParentsByChild[targetBtrId] = parents;
                            }
                            parents.Add(bid);
                        }
                    }
                }
            }

            string? comments = string.IsNullOrEmpty(btr.Comments) ? null : btr.Comments;
            rawRecords.Add((
                bid,
                btr.Name,
                btr.Handle.ToString(),
                btr.IsAnonymous,
                btr.IsLayout,
                btr.IsFromExternalReference,
                btr.IsFromOverlayReference,
                btr.IsDynamicBlock,
                comments,
                entCount,
                attrTags,
                nested.OrderBy(n => n, StringComparer.OrdinalIgnoreCase).ToList()
            ));
        }

        // Helper: compute total affected instances (ModelSpace + PaperSpace Layouts + nested parent expansion)
        var effectiveCache = new Dictionary<ObjectId, ulong>();
        ulong ComputeEffectiveAffected(ObjectId id, HashSet<ObjectId> visiting)
        {
            if (effectiveCache.TryGetValue(id, out var cached)) return cached;
            if (!visiting.Add(id)) return 1;
            ulong total = msRefCounts.GetValueOrDefault(id) + layoutRefCounts.GetValueOrDefault(id);
            if (nestedParentsByChild.TryGetValue(id, out var parentIds))
            {
                foreach (var pid in parentIds)
                {
                    ulong parentAffected = ComputeEffectiveAffected(pid, visiting);
                    total += Math.Max(1UL, parentAffected);
                }
            }
            visiting.Remove(id);
            effectiveCache[id] = total;
            return total;
        }

        foreach (var rec in rawRecords)
        {
            ulong msRefs = msRefCounts.GetValueOrDefault(rec.BtrId);
            ulong layRefs = layoutRefCounts.GetValueOrDefault(rec.BtrId);
            ulong nestedDirect = nestedParentsByChild.TryGetValue(rec.BtrId, out var pList) ? (ulong)pList.Count : 0UL;
            ulong directTotal = msRefs + layRefs + nestedDirect;
            ulong effectiveTotal = ComputeEffectiveAffected(rec.BtrId, new HashSet<ObjectId>());

            blocks.Add(new BlockInfoDto
            {
                Name = rec.Name,
                Handle = rec.Handle,
                IsAnonymous = rec.IsAnonymous,
                IsLayout = rec.IsLayout,
                IsFromXref = rec.IsFromXref,
                IsOverlayXref = rec.IsOverlayXref,
                IsDynamic = rec.IsDynamic,
                Description = rec.Description,
                EntityCount = rec.EntityCount,
                ReferenceCount = directTotal,
                ModelSpaceReferenceCount = msRefs,
                LayoutReferenceCount = layRefs,
                NestedReferenceCount = nestedDirect,
                TotalAffectedReferenceCount = effectiveTotal,
                LockedLayerReferenceHandles = lockedRefHandlesByBtr.TryGetValue(rec.BtrId, out var lockedHandles)
                    ? lockedHandles.Distinct(StringComparer.OrdinalIgnoreCase).OrderBy(h => h, StringComparer.OrdinalIgnoreCase).ToList()
                    : new List<string>(),
                AttributeTags = rec.AttrTags,
                NestedBlockNames = rec.NestedNames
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

    public static ListStylesResultDto ListStyles(DocumentRouter router, RequestExecutionContext ctx)
    {
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;
        var textStyles = new List<TextStyleInfoDto>();
        var dimStyles = new List<DimStyleInfoDto>();
        var tableStyles = new List<TableStyleInfoDto>();
        var linetypes = new List<LinetypeInfoDto>();
        string? curTextStyle = null;
        string? curDimStyle = null;
        string? curTableStyle = null;
        string? curLinetype = null;

        using var tr = db.TransactionManager.StartTransaction();

        var tst = (TextStyleTable)tr.GetObject(db.TextStyleTableId, OpenMode.ForRead);
        var textStyleIdToName = new Dictionary<ObjectId, string>();
        foreach (ObjectId id in tst)
        {
            if (id.IsErased) continue;
            if (tr.GetObject(id, OpenMode.ForRead, false) is not TextStyleTableRecord rec) continue;
            if (string.IsNullOrWhiteSpace(rec.Name)) continue;
            textStyleIdToName[id] = rec.Name;
            bool isCur = id == db.Textstyle;
            if (isCur) curTextStyle = rec.Name;
            string fontName = rec.FileName ?? string.Empty;
            if (string.IsNullOrWhiteSpace(fontName))
            {
                try { fontName = rec.Font.TypeFace ?? string.Empty; } catch { }
            }
            string? bigFont = string.IsNullOrWhiteSpace(rec.BigFontFileName) ? null : rec.BigFontFileName;
            bool isAnnot = false;
            try { isAnnot = rec.Annotative == AnnotativeStates.True; } catch { }
            textStyles.Add(new TextStyleInfoDto
            {
                Name = rec.Name,
                FontName = fontName,
                BigFontName = bigFont,
                TextSize = rec.TextSize,
                WidthFactor = rec.XScale,
                IsAnnotative = isAnnot,
                IsCurrent = isCur
            });
        }

        var dst = (DimStyleTable)tr.GetObject(db.DimStyleTableId, OpenMode.ForRead);
        foreach (ObjectId id in dst)
        {
            if (id.IsErased) continue;
            if (tr.GetObject(id, OpenMode.ForRead, false) is not DimStyleTableRecord rec) continue;
            bool isCur = id == db.Dimstyle;
            if (isCur) curDimStyle = rec.Name;
            textStyleIdToName.TryGetValue(rec.Dimtxsty, out var tsName);
            dimStyles.Add(new DimStyleInfoDto
            {
                Name = rec.Name,
                TextStyle = tsName,
                TextHeight = rec.Dimtxt,
                ArrowSize = rec.Dimasz,
                DimScale = rec.Dimscale,
                IsCurrent = isCur
            });
        }

        if (!db.TableStyleDictionaryId.IsNull && !db.TableStyleDictionaryId.IsErased)
        {
            var tsd = (DBDictionary)tr.GetObject(db.TableStyleDictionaryId, OpenMode.ForRead);
            foreach (DBDictionaryEntry entry in tsd)
            {
                if (entry.Value.IsErased) continue;
                bool isCur = entry.Value == db.Tablestyle;
                if (isCur) curTableStyle = entry.Key;
                tableStyles.Add(new TableStyleInfoDto
                {
                    Name = entry.Key,
                    IsCurrent = isCur
                });
            }
        }

        var ltt = (LinetypeTable)tr.GetObject(db.LinetypeTableId, OpenMode.ForRead);
        foreach (ObjectId id in ltt)
        {
            if (id.IsErased) continue;
            if (tr.GetObject(id, OpenMode.ForRead, false) is not LinetypeTableRecord rec) continue;
            bool isCur = id == db.Celtype;
            if (isCur) curLinetype = rec.Name;
            linetypes.Add(new LinetypeInfoDto
            {
                Name = rec.Name,
                Description = rec.AsciiDescription ?? string.Empty,
                PatternLength = rec.PatternLength,
                IsCurrent = isCur
            });
        }

        tr.Commit();
        textStyles.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase));
        dimStyles.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase));
        tableStyles.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase));
        linetypes.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.OrdinalIgnoreCase));

        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;

        return new ListStylesResultDto
        {
            DrawingToken = router.GetDrawingToken(db),
            CurrentTextStyle = curTextStyle,
            CurrentDimStyle = curDimStyle,
            CurrentTableStyle = curTableStyle,
            CurrentLinetype = curLinetype,
            TextStyles = textStyles,
            DimStyles = dimStyles,
            TableStyles = tableStyles,
            Linetypes = linetypes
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
                        var vpBounds = new BoundingBox3DDto
                        {
                            Min = new Point3DDto { X = vp.CenterPoint.X - vp.Width * 0.5, Y = vp.CenterPoint.Y - vp.Height * 0.5, Z = 0.0 },
                            Max = new Point3DDto { X = vp.CenterPoint.X + vp.Width * 0.5, Y = vp.CenterPoint.Y + vp.Height * 0.5, Z = 0.0 }
                        };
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
                            Locked = vp.Locked,
                            StandardScale = vp.StandardScale.ToString(),
                            IsOn = vp.On,
                            Layer = vp.Layer,
                            Bounds = vpBounds
                        });
                    }
                }
            }

            string? mediaName = null;
            double? paperW = null;
            double? paperH = null;
            string? paperUnits = null;
            PlotMarginsMmDto? marginsDto = null;
            BoundingBox3DDto? printableBounds = null;
            string? plotRot = null;
            string? styleSheet = null;
            double? scaleNum = null;
            double? scaleDen = null;
            BoundingBox3DDto? suggestedZone = null;

            try
            {
                mediaName = string.IsNullOrWhiteSpace(layout.CanonicalMediaName) ? null : layout.CanonicalMediaName;
                paperUnits = layout.PlotPaperUnits switch
                {
                    PlotPaperUnit.Inches => "inches",
                    PlotPaperUnit.Millimeters => "millimeters",
                    PlotPaperUnit.Pixels => "pixels",
                    _ => "unknown"
                };
                plotRot = layout.PlotRotation switch
                {
                    PlotRotation.Degrees000 => "degrees_000",
                    PlotRotation.Degrees090 => "degrees_090",
                    PlotRotation.Degrees180 => "degrees_180",
                    PlotRotation.Degrees270 => "degrees_270",
                    _ => layout.PlotRotation.ToString()
                };
                styleSheet = string.IsNullOrWhiteSpace(layout.CurrentStyleSheet) ? null : layout.CurrentStyleSheet;
                var psSize = layout.PlotPaperSize;
                if (double.IsFinite(psSize.X) && double.IsFinite(psSize.Y) && psSize.X > 0 && psSize.Y > 0)
                {
                    double factor = layout.PlotPaperUnits == PlotPaperUnit.Inches ? 25.4 : 1.0;
                    bool rot90 = layout.PlotRotation == PlotRotation.Degrees090 || layout.PlotRotation == PlotRotation.Degrees270;
                    paperW = Math.Round((rot90 ? psSize.Y : psSize.X) * factor, 3);
                    paperH = Math.Round((rot90 ? psSize.X : psSize.Y) * factor, 3);
                    var mg = layout.PlotPaperMargins;
                    marginsDto = new PlotMarginsMmDto
                    {
                        Left = Math.Round(mg.MinPoint.X * factor, 3),
                        Bottom = Math.Round(mg.MinPoint.Y * factor, 3),
                        Right = Math.Round(mg.MaxPoint.X * factor, 3),
                        Top = Math.Round(mg.MaxPoint.Y * factor, 3)
                    };
                    if (!layout.ModelType)
                    {
                        double pMinX = marginsDto.Left;
                        double pMinY = marginsDto.Bottom;
                        double pMaxX = Math.Max(pMinX, paperW.Value - marginsDto.Right);
                        double pMaxY = Math.Max(pMinY, paperH.Value - marginsDto.Top);
                        printableBounds = new BoundingBox3DDto
                        {
                            Min = new Point3DDto { X = pMinX, Y = pMinY, Z = 0.0 },
                            Max = new Point3DDto { X = pMaxX, Y = pMaxY, Z = 0.0 }
                        };
                        // Suggest a read-only candidate table strip inside printable bounds to the right of active viewports if >= 45mm wide
                        double maxVpRight = pMinX;
                        foreach (var vp in viewports)
                        {
                            if (vp.Bounds is not null && vp.Bounds.Max.X > maxVpRight)
                                maxVpRight = vp.Bounds.Max.X;
                        }
                        double stripMinX = maxVpRight > pMinX ? maxVpRight + 5.0 : pMinX + (pMaxX - pMinX) * 0.68;
                        if (pMaxX - stripMinX >= 45.0 && pMaxY - pMinY >= 40.0)
                        {
                            suggestedZone = new BoundingBox3DDto
                            {
                                Min = new Point3DDto { X = Math.Round(stripMinX, 2), Y = Math.Round(pMinY + 5.0, 2), Z = 0.0 },
                                Max = new Point3DDto { X = Math.Round(pMaxX - 5.0, 2), Y = Math.Round(pMaxY - 5.0, 2), Z = 0.0 }
                            };
                        }
                    }
                }
                var cs = layout.CustomPrintScale;
                if (double.IsFinite(cs.Numerator) && double.IsFinite(cs.Denominator) && cs.Denominator > 0)
                {
                    scaleNum = cs.Numerator;
                    scaleDen = cs.Denominator;
                }
            }
            catch { /* Some minimal DXF files leave PlotSettings partially initialized */ }

            layouts.Add(new LayoutInfoDto
            {
                Name = layout.LayoutName,
                IsModelSpace = layout.ModelType,
                IsActive = string.Equals(layout.LayoutName, activeLayout, StringComparison.OrdinalIgnoreCase),
                TabOrder = layout.TabOrder,
                EntityCount = entCount,
                Viewports = viewports,
                CanonicalMediaName = mediaName,
                PaperWidthMm = paperW,
                PaperHeightMm = paperH,
                PlotPaperUnits = paperUnits,
                PlotMarginsMm = marginsDto,
                PrintableBounds = printableBounds,
                PlotRotation = plotRot,
                PlotStyleSheet = styleSheet,
                PlotScaleNumerator = scaleNum,
                PlotScaleDenominator = scaleDen,
                SuggestedTableZone = suggestedZone,
                PaperSpaceWriteEnabled = false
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
            if (tr.GetObject(br.BlockTableRecord, OpenMode.ForRead, false) is BlockTableRecord btr &&
                btr.IsFromExternalReference)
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

        string entSpace = "model_space";
        try
        {
            if (!ent.OwnerId.IsNull && !ent.OwnerId.IsErased &&
                tr.GetObject(ent.OwnerId, OpenMode.ForRead, false) is BlockTableRecord ownerBtr &&
                ownerBtr.IsLayout &&
                !string.Equals(ownerBtr.Name, BlockTableRecord.ModelSpace, StringComparison.OrdinalIgnoreCase))
            {
                entSpace = "paper_space";
            }
        }
        catch { /* fallback to model_space */ }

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
            Space = entSpace,
            IsFromXref = isXref,
            IsOnLockedLayer = lockedLayers.Contains(ent.Layer),
            Bounds = bounds,
            Geometry = geometry,
            Metadata = BuildEntityMetadata(ent, tr)
        };
    }

    internal enum OcsNormalKind
    {
        PlusZ,
        MinusZ,
        Tilted,
        Invalid
    }

    internal static OcsNormalKind ClassifyOcsNormal(Vector3d normal)
    {
        if (!double.IsFinite(normal.X) || !double.IsFinite(normal.Y) || !double.IsFinite(normal.Z))
            return OcsNormalKind.Invalid;
        double len = normal.Length;
        if (len <= 1e-12)
            return OcsNormalKind.Invalid;
        double nz = normal.Z / len;
        if (nz >= 1.0 - 1e-6) return OcsNormalKind.PlusZ;
        if (nz <= -1.0 + 1e-6) return OcsNormalKind.MinusZ;
        return OcsNormalKind.Tilted;
    }

    /// <summary>
    /// Compute the effective WCS normal, bulge flip flag, and OCS planarity classification
    /// for a Polyline optionally transformed by <paramref name="xf"/>.
    /// For planar -Z polylines (or 2D-mirrored block transforms), WCS vertices are always
    /// extracted via <see cref="Polyline.GetPoint3dAt"/> and bulge sign is inverted when
    /// the OCS (Ax, Ay) frame projects with negative 2D orientation onto WCS XY.
    /// </summary>
    internal static (Vector3d EffNormal, bool FlipBulge, OcsNormalKind Kind) ComputePolylineWcsFrame(Polyline pl, Matrix3d xf)
    {
        bool isId = xf == Matrix3d.Identity;
        var (ax, ay, _) = ComputeOcsBasis(pl.Normal);
        var ux = isId ? ax : ax.TransformBy(xf);
        var uy = isId ? ay : ay.TransformBy(xf);
        var cross3 = ux.CrossProduct(uy);
        var effNormal = cross3.Length > 1e-12 ? cross3.GetNormal() : Vector3d.ZAxis;
        var kind = ClassifyOcsNormal(effNormal);
        double cross2d = ux.X * uy.Y - ux.Y * uy.X;
        bool flipBulge = cross2d < 0.0;
        return (effNormal, flipBulge, kind);
    }

    private static Dictionary<string, object?> BuildEntityMetadata(Entity ent, Transaction tr, Matrix3d? xfOpt = null)
    {
        var meta = new Dictionary<string, object?>();
        if (ent is Polyline pl)
        {
            var xf = xfOpt ?? Matrix3d.Identity;
            bool isId = xf == Matrix3d.Identity;
            var (effNormal, _, kind) = ComputePolylineWcsFrame(pl, xf);
            if (kind == OcsNormalKind.MinusZ)
            {
                meta["ocs_normal"] = ToDto(effNormal);
                meta["ocs_to_wcs_normalized"] = true;
            }
            else if (kind == OcsNormalKind.Tilted || kind == OcsNormalKind.Invalid)
            {
                meta["is_tilted_ocs"] = true;
                meta["ocs_normal"] = ToDto(effNormal);
                meta["ocs_warning"] = "Polyline lies in a tilted 3D OCS plane (non-XY); 2D vertices carry WCS XY projection only (Z varies per vertex) and 2D exact queries/edits are unsupported.";
                var pts3d = new List<Point3DDto>(pl.NumberOfVertices);
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var p3 = pl.GetPoint3dAt(i);
                    pts3d.Add(ToDto(isId ? p3 : p3.TransformBy(xf)));
                }
                meta["vertices_3d_wcs"] = pts3d;
            }
        }
        ObjectId styleId = ent switch
        {
            DBText dbt => dbt.TextStyleId,
            MText mtxt => mtxt.TextStyleId,
            _ => ObjectId.Null
        };
        if (!styleId.IsNull && !styleId.IsErased)
        {
            try
            {
                if (tr.GetObject(styleId, OpenMode.ForRead, false) is TextStyleTableRecord tstr)
                {
                    if (!string.IsNullOrWhiteSpace(tstr.Name))
                        meta["text_style"] = tstr.Name;
                    var fontFace = !string.IsNullOrWhiteSpace(tstr.Font.TypeFace)
                        ? tstr.Font.TypeFace
                        : tstr.FileName;
                    if (!string.IsNullOrWhiteSpace(fontFace))
                        meta["font_name"] = fontFace;
                }
            }
            catch { }
        }
        return meta;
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
        BlockTableRecord? btr;
        try
        {
            btr = tr.GetObject(br.BlockTableRecord, OpenMode.ForRead, false) as BlockTableRecord;
        }
        catch
        {
            return;
        }
        if (btr is null || btr.IsUnloaded) return;

        Matrix3d composed;
        string brName;
        try
        {
            composed = parentTransform * br.BlockTransform;
            brName = br.Name;
        }
        catch
        {
            return;
        }
        var nextInstancePath = new List<string>(parentInstancePath.Count + 1);
        nextInstancePath.AddRange(parentInstancePath);
        nextInstancePath.Add(br.Handle.ToString());

        var nextBlockNamePath = new List<string>(parentBlockNamePath.Count + 1);
        nextBlockNamePath.AddRange(parentBlockNamePath);
        nextBlockNamePath.Add(brName);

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
            Entity? child;
            try
            {
                child = tr.GetObject(eid, OpenMode.ForRead, false) as Entity;
            }
            catch
            {
                continue;
            }
            if (child is null || child.IsErased) continue;
            if (!child.Visible) continue;
            if (child is AttributeDefinition) continue; // Skip uninstantiated template ATTDEFs

            if (child is BlockReference nestedBr && child is not Table)
            {
                // Window-cull nested blocks before recursing so multi-floor Xrefs don't exhaust safety cap on off-window floors
                BoundingBox3DDto? nestedBounds = null;
                if (window is not null)
                {
                    nestedBounds = TransformBounds(TryGetBounds(nestedBr), xf);
                    if (nestedBounds is not null && !Intersects2D(nestedBounds, window))
                        continue;
                }

                // For top-level Xref containers (depth 1), also emit direct nested BlockReference summaries
                // (preserving block name, attributes, rotation, and bounds for architectural door/fixture recognition)
                if (btr.IsFromExternalReference && depth == 1)
                {
                    var effBrLayer = (string.Equals(nestedBr.Layer, "0", StringComparison.Ordinal) && !string.IsNullOrEmpty(inheritLayer0))
                        ? inheritLayer0!
                        : nestedBr.Layer;
                    bool layerOk = layerFilter is null || layerFilter.Contains(effBrLayer);
                    bool typeOk = typeFilter is null || typeFilter.Contains("block_reference");
                    if (layerOk && typeOk)
                    {
                        try
                        {
                            var brGeom = BuildGeometryPayload(nestedBr, tr, xf);
                            var brBb = nestedBounds ?? TransformBounds(TryGetBounds(nestedBr), xf);
                            if (window is null || (brBb is not null && Intersects2D(brBb, window)))
                            {
                                var nestedHandle = nestedBr.Handle.ToString();
                                output.Add(new CadEntityDto
                                {
                                    Handle = $"{pathKey}:{nestedHandle}",
                                    PersistentId = $"dwg:{hostDb.FingerprintGuid}:{pathKey}:{nestedHandle}",
                                    SourceEntityHandle = nestedHandle,
                                    EntityType = "block_reference",
                                    Layer = effBrLayer,
                                    ColorIndex = nestedBr.ColorIndex,
                                    Linetype = nestedBr.Linetype,
                                    Lineweight = (int)nestedBr.LineWeight,
                                    Space = "model_space",
                                    IsFromXref = true,
                                    IsOnLockedLayer = lockedLayers.Contains(effBrLayer),
                                    Bounds = brBb,
                                    Geometry = brGeom,
                                    ParentBlockHandle = immediateParentHandle,
                                    ParentBlockName = immediateParentName,
                                    BlockInstancePath = new List<string>(instancePath),
                                    BlockNamePath = new List<string>(blockNamePath),
                                    BlockDepth = depth
                                });
                            }
                        }
                        catch
                        {
                            // Skip malformed nested block summary; expansion below still runs safely
                        }
                    }
                }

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

            Dictionary<string, object?> geom;
            BoundingBox3DDto? bounds;
            try
            {
                geom = BuildGeometryPayload(child, tr, xf);
                bounds = TryComputeFastBounds(child, xf) ?? TransformBounds(TryGetBounds(child), xf);
            }
            catch
            {
                // Real-world Xrefs/blocks may contain degenerate curves (e.g. zero-length bulged segments or corrupt splines);
                // skip only the malformed entity instead of aborting the entire drawing query with eInvalidInput.
                continue;
            }
            if (window is not null && (bounds is null || !Intersects2D(bounds, window))) continue;

            // Match entity_type to the actual transformed geometry payload (e.g., a non-uniformly
            // scaled Circle/Arc inside a block becomes an exact Ellipse, or Generic if degenerate).
            string geomKind = geom.TryGetValue("kind", out var kObj) && kObj is string ks ? ks : string.Empty;
            object entityType = geomKind switch
            {
                "ellipse" => "ellipse",
                "generic" when child is Circle or Arc or Ellipse => new Dictionary<string, string> { ["other"] = "DegenerateCurve" },
                _ => child switch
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
                }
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
                BlockDepth = depth,
                Metadata = BuildEntityMetadata(child, tr, xf)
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

    /// <summary>
    /// AutoCAD Arbitrary Axis Algorithm: computes exact orthonormal OCS (Ax, Ay, Az) from extrusion normal.
    /// </summary>
    internal static (Vector3d Ax, Vector3d Ay, Vector3d Az) ComputeOcsBasis(Vector3d normal)
    {
        var az = normal.Length > 1e-12 ? normal.GetNormal() : Vector3d.ZAxis;
        const double Bound = 1.0 / 64.0;
        var refAxis = (Math.Abs(az.X) < Bound && Math.Abs(az.Y) < Bound)
            ? Vector3d.YAxis
            : Vector3d.ZAxis;
        var ax = refAxis.CrossProduct(az).GetNormal();
        var ay = az.CrossProduct(ax).GetNormal();
        return (ax, ay, az);
    }

    private static double NormalizeAngleTau(double a)
    {
        const double Tau = Math.PI * 2.0;
        double r = a % Tau;
        return r < 0.0 ? r + Tau : r;
    }

    private static double ArcSweepRad(double startAngle, double endAngle)
    {
        const double Tau = Math.PI * 2.0;
        double delta = NormalizeAngleTau(endAngle - startAngle);
        return delta <= 1e-9 ? Tau : delta;
    }

    /// <summary>
    /// Exact analytical 3D bounding box for any parametric conic curve
    /// P(t) = center + u*cos(t) + v*sin(t), t in [startAngle, startAngle + sweep].
    /// Zero discretization error for arcs, circles, ellipses, and affine-transformed block conics.
    /// </summary>
    private static BoundingBox3DDto? ComputeAnalyticalConicBounds(
        Point3d center,
        Vector3d u,
        Vector3d v,
        double startAngle,
        double sweep)
    {
        const double Tau = Math.PI * 2.0;
        if (!double.IsFinite(center.X) || !double.IsFinite(center.Y) || !double.IsFinite(center.Z) ||
            !double.IsFinite(u.X) || !double.IsFinite(u.Y) || !double.IsFinite(u.Z) ||
            !double.IsFinite(v.X) || !double.IsFinite(v.Y) || !double.IsFinite(v.Z))
        {
            return null;
        }

        if (sweep >= Tau - 1e-9)
        {
            double hx = Math.Sqrt(u.X * u.X + v.X * v.X);
            double hy = Math.Sqrt(u.Y * u.Y + v.Y * v.Y);
            double hz = Math.Sqrt(u.Z * u.Z + v.Z * v.Z);
            return new BoundingBox3DDto
            {
                Min = new Point3DDto { X = center.X - hx, Y = center.Y - hy, Z = center.Z - hz },
                Max = new Point3DDto { X = center.X + hx, Y = center.Y + hy, Z = center.Z + hz }
            };
        }

        Point3d Eval(double t)
        {
            double c = Math.Cos(t), s = Math.Sin(t);
            return new Point3d(
                center.X + u.X * c + v.X * s,
                center.Y + u.Y * c + v.Y * s,
                center.Z + u.Z * c + v.Z * s);
        }

        var pts = new List<Point3d>(8)
        {
            Eval(startAngle),
            Eval(startAngle + sweep)
        };

        double s0 = NormalizeAngleTau(startAngle);
        void AddCritical(double ui, double vi)
        {
            if (ui * ui + vi * vi <= 1e-24) return;
            double tCrit = Math.Atan2(vi, ui);
            foreach (double cand in new[] { tCrit, tCrit + Math.PI })
            {
                double rel = NormalizeAngleTau(cand - s0);
                if (rel <= sweep + 1e-9)
                {
                    pts.Add(Eval(cand));
                }
            }
        }

        AddCritical(u.X, v.X);
        AddCritical(u.Y, v.Y);
        AddCritical(u.Z, v.Z);
        return BoundsFromPoints(pts);
    }

    /// <summary>
    /// Converts an affine-transformed circle/arc/ellipse P'(t) = ctr + u*cos(t) + v*sin(t)
    /// into either an exact Circle/Arc (only if |u| == |v| and u ⟂ v), an exact Ellipse via
    /// 2x2 Gram principal-axis diagonalization (if non-uniformly scaled/sheared), or a Generic
    /// unsupported fallback (if degenerate).
    /// </summary>
    private static Dictionary<string, object?> BuildTransformedConicPayload(
        Point3d ctr,
        Vector3d u,
        Vector3d v,
        double startAngle,
        double sweep,
        bool isFull)
    {
        const double Tau = Math.PI * 2.0;
        double lu = u.Length;
        double lv = v.Length;
        double maxL = Math.Max(lu, lv);
        if (!double.IsFinite(maxL) || lu <= 1e-9 || lv <= 1e-9)
        {
            return new Dictionary<string, object?>
            {
                ["kind"] = "generic",
                ["summary"] = "degenerate_transformed_conic"
            };
        }

        var cross = u.CrossProduct(v);
        double crossLen = cross.Length;
        if (crossLen <= 1e-12 * lu * lv)
        {
            return new Dictionary<string, object?>
            {
                ["kind"] = "generic",
                ["summary"] = "collinear_degenerate_transformed_conic"
            };
        }

        double dot = u.DotProduct(v);
        bool isUniformCircle = Math.Abs(lu - lv) <= 1e-6 * maxL && Math.Abs(dot) <= 1e-6 * lu * lv;
        if (isUniformCircle)
        {
            double rad = 0.5 * (lu + lv);
            var norm = cross.GetNormal();
            if (isFull)
            {
                return new Dictionary<string, object?>
                {
                    ["kind"] = "circle",
                    ["center"] = ToDto(ctr),
                    ["radius"] = rad,
                    ["normal"] = ToDto(norm)
                };
            }
            // Express transformed u,v in the canonical OCS basis of norm so start/end angles match AutoCAD OCS exactly!
            var (ax, ay, _) = ComputeOcsBasis(norm);
            double theta0 = Math.Atan2(u.DotProduct(ay), u.DotProduct(ax));
            double sa = NormalizeAngleTau(startAngle + theta0);
            double ea = NormalizeAngleTau(sa + sweep);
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

        // Non-uniform scaling / shear: diagonalize the 2x2 Gram matrix to obtain exact orthogonal principal semi-axes!
        double phi = 0.5 * Math.Atan2(2.0 * dot, lu * lu - lv * lv);
        double cp = Math.Cos(phi), sp = Math.Sin(phi);
        var aVec = u * cp + v * sp;
        var bVec = -u * sp + v * cp;
        if (bVec.Length > aVec.Length)
        {
            phi += Math.PI * 0.5;
            cp = Math.Cos(phi);
            sp = Math.Sin(phi);
            aVec = u * cp + v * sp;
            bVec = -u * sp + v * cp;
        }

        double aLen = aVec.Length;
        double bLen = bVec.Length;
        if (aLen <= 1e-9 || bLen <= 1e-9)
        {
            return new Dictionary<string, object?>
            {
                ["kind"] = "generic",
                ["summary"] = "degenerate_transformed_ellipse"
            };
        }

        double ratio = Math.Clamp(bLen / aLen, 1e-9, 1.0);
        var eCross = aVec.CrossProduct(bVec);
        var eNorm = eCross.Length > 1e-12 ? eCross.GetNormal() : Vector3d.ZAxis;
        double eStart = isFull ? 0.0 : NormalizeAngleTau(startAngle - phi);
        double eEnd = isFull ? Tau : eStart + sweep;

        return new Dictionary<string, object?>
        {
            ["kind"] = "ellipse",
            ["center"] = ToDto(ctr),
            ["major_axis"] = ToDto(aVec),
            ["radius_ratio"] = ratio,
            ["start_angle_rad"] = eStart,
            ["end_angle_rad"] = eEnd,
            ["normal"] = ToDto(eNorm)
        };
    }

    internal static BoundingBox3DDto? TryComputeFastBounds(Entity ent, Matrix3d xf)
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
                var (ax, ay, _) = ComputeOcsBasis(c.Normal);
                var ctr = isId ? c.Center : c.Center.TransformBy(xf);
                var u = isId ? ax * c.Radius : (ax * c.Radius).TransformBy(xf);
                var v = isId ? ay * c.Radius : (ay * c.Radius).TransformBy(xf);
                return ComputeAnalyticalConicBounds(ctr, u, v, 0.0, Math.PI * 2.0);
            }
            case Arc a:
            {
                var (ax, ay, _) = ComputeOcsBasis(a.Normal);
                var ctr = isId ? a.Center : a.Center.TransformBy(xf);
                var u = isId ? ax * a.Radius : (ax * a.Radius).TransformBy(xf);
                var v = isId ? ay * a.Radius : (ay * a.Radius).TransformBy(xf);
                double sweep = ArcSweepRad(a.StartAngle, a.EndAngle);
                return ComputeAnalyticalConicBounds(ctr, u, v, a.StartAngle, sweep);
            }
            case Polyline pl when pl.NumberOfVertices > 0:
            {
                bool hasBulge = false;
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    if (Math.Abs(pl.GetBulgeAt(i)) > 1e-9) { hasBulge = true; break; }
                }
                if (hasBulge && isId)
                {
                    return TryGetBounds(pl); // Use AutoCAD exact GeometricExtents for bulged polylines
                }
                var pts = new List<Point3d>(pl.NumberOfVertices * (hasBulge ? 4 : 1));
                int segCount = pl.Closed ? pl.NumberOfVertices : Math.Max(0, pl.NumberOfVertices - 1);
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    var p = pl.GetPoint3dAt(i);
                    pts.Add(isId ? p : p.TransformBy(xf));
                }
                if (hasBulge)
                {
                    for (int i = 0; i < segCount; i++)
                    {
                        if (Math.Abs(pl.GetBulgeAt(i)) <= 1e-9) continue;
                        try
                        {
                            var arcSeg = pl.GetArcSegmentAt(i);
                            var ctrT = arcSeg.Center.TransformBy(xf);
                            var refDir = arcSeg.ReferenceVector.GetNormal();
                            var orthoDir = arcSeg.Normal.CrossProduct(refDir).GetNormal();
                            var uT = (refDir * arcSeg.Radius).TransformBy(xf);
                            var vT = (orthoDir * arcSeg.Radius).TransformBy(xf);
                            double sa = arcSeg.StartAngle;
                            double ea = arcSeg.EndAngle;
                            var arcBb = ComputeAnalyticalConicBounds(ctrT, uT, vT, sa, ArcSweepRad(sa, ea));
                            if (arcBb is not null)
                            {
                                pts.Add(new Point3d(arcBb.Min.X, arcBb.Min.Y, arcBb.Min.Z));
                                pts.Add(new Point3d(arcBb.Max.X, arcBb.Max.Y, arcBb.Max.Z));
                            }
                        }
                        catch
                        {
                            // Zero-length or degenerate bulged segment (coincident vertices) throws eInvalidInput in AutoCAD
                        }
                    }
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
                var u = isId ? el.MajorAxis : el.MajorAxis.TransformBy(xf);
                var v = isId ? el.MinorAxis : el.MinorAxis.TransformBy(xf);
                double rawDiff = el.EndAngle - el.StartAngle;
                const double Tau = Math.PI * 2.0;
                double sweep = (Math.Abs(rawDiff) < 1e-9 || Math.Abs(Math.Abs(rawDiff) - Tau) < 1e-6)
                    ? Tau
                    : ArcSweepRad(el.StartAngle, el.EndAngle);
                return ComputeAnalyticalConicBounds(ctr, u, v, el.StartAngle, sweep);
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
                if (isId)
                {
                    var exactBb = TryGetBounds(txt);
                    if (exactBb is not null) return exactBb;
                }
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
                if (isId)
                {
                    var exactBb = TryGetBounds(mt);
                    if (exactBb is not null) return exactBb;
                }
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
                var (effNormal, flipBulge, ocsKind) = ComputePolylineWcsFrame(pl, xf);
                var verts = new List<PolylineVertexDto>(pl.NumberOfVertices);
                double elev = pl.NumberOfVertices > 0
                    ? (isId ? pl.GetPoint3dAt(0).Z : pl.GetPoint3dAt(0).TransformBy(xf).Z)
                    : (ocsKind == OcsNormalKind.MinusZ ? -pl.Elevation : pl.Elevation);
                bool negateBulge = ocsKind is OcsNormalKind.PlusZ or OcsNormalKind.MinusZ && flipBulge;
                for (int i = 0; i < pl.NumberOfVertices; i++)
                {
                    // Always convert OCS -> WCS via GetPoint3dAt (never emit raw OCS GetPoint2dAt as WCS!).
                    var pt3 = isId ? pl.GetPoint3dAt(i) : pl.GetPoint3dAt(i).TransformBy(xf);
                    if (i == 0) elev = pt3.Z;
                    double b = pl.GetBulgeAt(i);
                    double outBulge = negateBulge ? -b : b;
                    if (outBulge == 0.0) outBulge = 0.0;
                    verts.Add(new PolylineVertexDto
                    {
                        X = pt3.X,
                        Y = pt3.Y,
                        Bulge = outBulge,
                        StartWidth = pl.GetStartWidthAt(i),
                        EndWidth = pl.GetEndWidthAt(i)
                    });
                }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "polyline",
                    ["vertices"] = verts,
                    ["closed"] = pl.Closed,
                    ["elevation"] = elev,
                    ["normal"] = ToDto(effNormal)
                };
            }
            case Circle c:
            {
                if (isId)
                {
                    return new Dictionary<string, object?>
                    {
                        ["kind"] = "circle",
                        ["center"] = ToDto(c.Center),
                        ["radius"] = c.Radius,
                        ["normal"] = ToDto(c.Normal)
                    };
                }
                var (ax, ay, _) = ComputeOcsBasis(c.Normal);
                var ctr = c.Center.TransformBy(xf);
                var u = (ax * c.Radius).TransformBy(xf);
                var v = (ay * c.Radius).TransformBy(xf);
                return BuildTransformedConicPayload(ctr, u, v, 0.0, Math.PI * 2.0, isFull: true);
            }
            case Arc a:
            {
                if (isId)
                {
                    return new Dictionary<string, object?>
                    {
                        ["kind"] = "arc",
                        ["center"] = ToDto(a.Center),
                        ["radius"] = a.Radius,
                        ["start_angle_rad"] = a.StartAngle,
                        ["end_angle_rad"] = a.EndAngle,
                        ["normal"] = ToDto(a.Normal)
                    };
                }
                var (ax, ay, _) = ComputeOcsBasis(a.Normal);
                var ctr = a.Center.TransformBy(xf);
                var u = (ax * a.Radius).TransformBy(xf);
                var v = (ay * a.Radius).TransformBy(xf);
                double sweep = ArcSweepRad(a.StartAngle, a.EndAngle);
                return BuildTransformedConicPayload(ctr, u, v, a.StartAngle, sweep, isFull: false);
            }
            case Ellipse el:
            {
                if (isId)
                {
                    return new Dictionary<string, object?>
                    {
                        ["kind"] = "ellipse",
                        ["center"] = ToDto(el.Center),
                        ["major_axis"] = ToDto(el.MajorAxis),
                        ["radius_ratio"] = el.RadiusRatio,
                        ["start_angle_rad"] = el.StartAngle,
                        ["end_angle_rad"] = el.EndAngle,
                        ["normal"] = ToDto(el.Normal)
                    };
                }
                var ctr = el.Center.TransformBy(xf);
                var u = el.MajorAxis.TransformBy(xf);
                var v = el.MinorAxis.TransformBy(xf);
                const double Tau = Math.PI * 2.0;
                double rawDiff = el.EndAngle - el.StartAngle;
                bool isFull = Math.Abs(rawDiff) < 1e-9 || Math.Abs(Math.Abs(rawDiff) - Tau) < 1e-6;
                double sweep = isFull ? Tau : ArcSweepRad(el.StartAngle, el.EndAngle);
                return BuildTransformedConicPayload(ctr, u, v, el.StartAngle, sweep, isFull);
            }
            case Spline sp:
            {
                var ctrl = new List<Point3DDto>();
                try
                {
                    int nc = Math.Min(sp.NumControlPoints, 512);
                    for (int i = 0; i < nc; i++)
                    {
                        var p = sp.GetControlPointAt(i);
                        ctrl.Add(ToDto(isId ? p : p.TransformBy(xf)));
                    }
                }
                catch { }
                var fit = new List<Point3DDto>();
                try
                {
                    int nf = Math.Min(sp.NumFitPoints, 512);
                    for (int i = 0; i < nf; i++)
                    {
                        var p = sp.GetFitPointAt(i);
                        fit.Add(ToDto(isId ? p : p.TransformBy(xf)));
                    }
                }
                catch { }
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
            {
                var attrs = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                try
                {
                    foreach (ObjectId attId in br.AttributeCollection)
                    {
                        if (attId.IsNull || attId.IsErased) continue;
                        if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference attRef && !attRef.IsErased)
                        {
                            attrs[attRef.Tag] = attRef.TextString ?? string.Empty;
                        }
                    }
                }
                catch { }
                return new Dictionary<string, object?>
                {
                    ["kind"] = "block_reference",
                    ["block_name"] = br.Name,
                    ["insertion"] = ToDto(isId ? br.Position : br.Position.TransformBy(xf)),
                    ["scale"] = new Point3DDto { X = br.ScaleFactors.X, Y = br.ScaleFactors.Y, Z = br.ScaleFactors.Z },
                    ["rotation_rad"] = br.Rotation,
                    ["attributes"] = attrs
                };
            }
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

    /// <summary>
    /// Complete obstacle scanner for safe placement preview (`plan_object_placement`) and in-transaction write verification.
    /// Rejects PaperSpace explicitly with UNSUPPORTED_SPACE; never drops obstacles silently (sets complete=false on truncation/unmeasurable entities);
    /// decomposes enclosing frame blocks/polylines so outer border edges remain hard obstacles while empty interior stays usable and inner logos/text are fully protected.
    /// </summary>
    public static ScanPlacementObstaclesResultDto ScanPlacementObstacles(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var db = doc.Database;

        string ownerSpace = "model_space";
        BoundingBox3DDto? approvedZone = null;
        BoundingBox3DDto? scanWindow = null;
        var excludeHandles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            if (paramsElem.TryGetProperty("owner_space", out var osP) && osP.ValueKind == JsonValueKind.String)
                ownerSpace = (osP.GetString() ?? "model_space").Trim().ToLowerInvariant();
            if (paramsElem.TryGetProperty("approved_zone", out var azP) && azP.ValueKind == JsonValueKind.Object)
                approvedZone = ParseBounds(azP);
            if (paramsElem.TryGetProperty("scan_window", out var swP) && swP.ValueKind == JsonValueKind.Object)
                scanWindow = ParseBounds(swP);
            if (paramsElem.TryGetProperty("exclude_handles", out var exP) && exP.ValueKind == JsonValueKind.Array)
            {
                foreach (var h in exP.EnumerateArray())
                {
                    if (h.ValueKind == JsonValueKind.String && !string.IsNullOrWhiteSpace(h.GetString()))
                        excludeHandles.Add(h.GetString()!.Trim());
                }
            }
        }

        if (!string.Equals(ownerSpace, "model_space", StringComparison.OrdinalIgnoreCase))
        {
            throw new BridgeException(
                "UNSUPPORTED_SPACE",
                $"Placement scanning in '{ownerSpace}' is not supported yet; refusing to fall back to ModelSpace.");
        }
        if (approvedZone is null)
        {
            throw new BridgeException("INVALID_PARAMETERS", "scan_placement_obstacles requires 'approved_zone'.");
        }

        scanWindow ??= approvedZone;

        ScanPlacementObstaclesResultDto result;
        using (doc.LockDocument())
        using (router.BeginDryRunReadOnly(db))
        using (var tr = db.TransactionManager.StartTransaction())
        {
            result = CollectObstaclesInTransaction(db, tr, approvedZone, scanWindow, excludeHandles, ctx);
            result.DrawingToken = router.GetDrawingToken(db);
            tr.Commit();
        }

        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
        return result;
    }

    internal static ScanPlacementObstaclesResultDto CollectObstaclesInTransaction(
        Database db,
        Transaction tr,
        BoundingBox3DDto approvedZone,
        BoundingBox3DDto scanWindow,
        HashSet<string> excludeHandles,
        RequestExecutionContext ctx)
    {
        const int HardEntityCap = 250_000;
        const int HardObstacleCap = 60_000;

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForRead);
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        var hiddenLayers = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (ObjectId lid in lt)
        {
            if (lid.IsErased) continue;
            if (tr.GetObject(lid, OpenMode.ForRead, false) is LayerTableRecord ltr && (ltr.IsOff || ltr.IsFrozen))
            {
                hiddenLayers.Add(ltr.Name);
            }
        }

        var obstacles = new List<PlacementObstacleDto>();
        var unmeasurableEntities = new List<UnmeasurableEntityDto>();
        var expandedBlocks = new List<string>();
        var warnings = new List<string>();
        int totalScanned = 0;
        int unmeasurable = 0;
        bool complete = true;

        bool IsZeroInkNonRenderingEntity(Entity e, bool insideBlockDef)
        {
            if (insideBlockDef && e is AttributeDefinition) return true; // template only; rendered instances are AttributeReferences
            if (e is DBText dbt && string.IsNullOrWhiteSpace(dbt.TextString)) return true;
            if (e is MText mt && string.IsNullOrWhiteSpace(mt.Text)) return true;
            if (e is BlockReference brEmpty && e is not Table)
            {
                bool hasVisibleAtt = false;
                foreach (ObjectId aid in brEmpty.AttributeCollection)
                {
                    if (!aid.IsErased && tr.GetObject(aid, OpenMode.ForRead, false) is AttributeReference ar && !ar.Invisible && !string.IsNullOrWhiteSpace(ar.TextString))
                    {
                        hasVisibleAtt = true;
                        break;
                    }
                }
                if (!hasVisibleAtt)
                {
                    var bid = brEmpty.DynamicBlockTableRecord.IsValid ? brEmpty.DynamicBlockTableRecord : brEmpty.BlockTableRecord;
                    if (bid.IsValid && tr.GetObject(bid, OpenMode.ForRead) is BlockTableRecord btrEmpty)
                    {
                        bool anyVisible = false;
                        foreach (ObjectId cid in btrEmpty)
                        {
                            if (!cid.IsErased && tr.GetObject(cid, OpenMode.ForRead, false) is Entity ce && ce.Visible && ce is not AttributeDefinition)
                            {
                                anyVisible = true;
                                break;
                            }
                        }
                        if (!anyVisible) return true;
                    }
                }
            }
            return false;
        }

        BoundingBox3DDto? TryMeasureChildConservative(Entity child, Matrix3d xform, out string? failReason)
        {
            failReason = null;
            try
            {
                using var clone = child.Clone() as Entity;
                if (clone is not null)
                {
                    clone.TransformBy(xform);
                    var bbExact = TryGetBounds(clone);
                    if (bbExact is not null) return bbExact;
                }
            }
            catch
            {
                // Fallback below: non-uniformly scaled blocks can reject TransformBy on Arc/Circle/Hatch;
                // transform the 8 corners of the local GeometricExtents conservatively so we NEVER drop the obstacle!
            }

            try
            {
                var localBb = TryGetBounds(child);
                if (localBb is not null)
                {
                    var corners = new[]
                    {
                        new Point3d(localBb.Min.X, localBb.Min.Y, localBb.Min.Z).TransformBy(xform),
                        new Point3d(localBb.Max.X, localBb.Min.Y, localBb.Min.Z).TransformBy(xform),
                        new Point3d(localBb.Max.X, localBb.Max.Y, localBb.Min.Z).TransformBy(xform),
                        new Point3d(localBb.Min.X, localBb.Max.Y, localBb.Min.Z).TransformBy(xform),
                        new Point3d(localBb.Min.X, localBb.Min.Y, localBb.Max.Z).TransformBy(xform),
                        new Point3d(localBb.Max.X, localBb.Min.Y, localBb.Max.Z).TransformBy(xform),
                        new Point3d(localBb.Max.X, localBb.Max.Y, localBb.Max.Z).TransformBy(xform),
                        new Point3d(localBb.Min.X, localBb.Max.Y, localBb.Max.Z).TransformBy(xform),
                    };
                    var cons = BoundsFromPoints(corners);
                    if (cons is not null) return cons;
                }
                failReason = "GeometricExtents unavailable for child entity";
            }
            catch (Exception ex)
            {
                failReason = ex.Message;
            }
            return null;
        }

        BoundingBox3DDto? TryMeasureBlockConservative(BlockReference brObj, Matrix3d parentXform, int depth, out string? failReason)
        {
            failReason = null;
            if (depth > 4)
            {
                failReason = "Block nesting depth exceeded 4 during conservative bounds measurement";
                return null;
            }
            var combined = parentXform * brObj.BlockTransform;
            var allPts = new List<Point3d>();

            foreach (ObjectId attId in brObj.AttributeCollection)
            {
                if (attId.IsErased) continue;
                if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference att && !att.Invisible && !string.IsNullOrWhiteSpace(att.TextString))
                {
                    var abb = TryGetBounds(att);
                    if (abb is not null)
                    {
                        allPts.Add(new Point3d(abb.Min.X, abb.Min.Y, abb.Min.Z));
                        allPts.Add(new Point3d(abb.Max.X, abb.Max.Y, abb.Max.Z));
                    }
                }
            }

            var btrId = brObj.DynamicBlockTableRecord.IsValid ? brObj.DynamicBlockTableRecord : brObj.BlockTableRecord;
            if (!btrId.IsValid)
            {
                failReason = "BlockReference has invalid BlockTableRecord";
                return null;
            }
            var btr = (BlockTableRecord)tr.GetObject(btrId, OpenMode.ForRead);
            foreach (ObjectId cid in btr)
            {
                if (cid.IsErased) continue;
                if (tr.GetObject(cid, OpenMode.ForRead, false) is not Entity child || !child.Visible) continue;
                if (child is Xline or Ray) continue;
                if (IsZeroInkNonRenderingEntity(child, insideBlockDef: true)) continue;

                string childLayer = string.Equals(child.Layer, "0", StringComparison.OrdinalIgnoreCase) ? brObj.Layer : child.Layer;
                if (hiddenLayers.Contains(childLayer)) continue;

                BoundingBox3DDto? cbb;
                if (child is BlockReference nestedBr && child is not Table)
                {
                    cbb = TryMeasureBlockConservative(nestedBr, combined, depth + 1, out var nf);
                    if (cbb is null) { failReason = nf ?? "Nested block bounds unavailable"; return null; }
                }
                else
                {
                    cbb = TryMeasureChildConservative(child, combined, out var cf);
                    if (cbb is null) { failReason = cf ?? $"Child '{child.Handle}' ({ClassifyEntityKindKey(child)}) bounds unavailable"; return null; }
                }
                allPts.Add(new Point3d(cbb.Min.X, cbb.Min.Y, cbb.Min.Z));
                allPts.Add(new Point3d(cbb.Max.X, cbb.Max.Y, cbb.Max.Z));
            }

            if (allPts.Count == 0)
            {
                failReason = "BlockReference contains no measurable visible children";
                return null;
            }
            return BoundsFromPoints(allPts);
        }

        void RecordUnmeasurableBlocking(string hStr, Entity entObj, string layerName, string? blkName, string reason)
        {
            unmeasurable++;
            // P0.3 Fail-Closed: ANY potentially-affecting visible entity with unknown geometric bounds MUST mark scan incomplete & block writes!
            complete = false;
            if (unmeasurableEntities.Count < 64)
            {
                unmeasurableEntities.Add(new UnmeasurableEntityDto
                {
                    Handle = hStr,
                    EntityType = ClassifyEntityKindKey(entObj),
                    Layer = layerName,
                    BlockName = blkName,
                    Reason = reason,
                    PotentiallyAffectsZone = true
                });
            }
        }

        bool EnclosesZone(BoundingBox3DDto bb) =>
            bb.Min.X <= approvedZone.Min.X + 1e-3 &&
            bb.Max.X >= approvedZone.Max.X - 1e-3 &&
            bb.Min.Y <= approvedZone.Min.Y + 1e-3 &&
            bb.Max.Y >= approvedZone.Max.Y - 1e-3;

        double zoneArea = Math.Max(0.0, (approvedZone.Max.X - approvedZone.Min.X) * (approvedZone.Max.Y - approvedZone.Min.Y));
        bool ShouldExpandBlock(BoundingBox3DDto bb)
        {
            if (EnclosesZone(bb)) return true;
            if (zoneArea <= 1e-6) return false;
            double ix = Math.Max(0.0, Math.Min(bb.Max.X, approvedZone.Max.X) - Math.Max(bb.Min.X, approvedZone.Min.X));
            double iy = Math.Max(0.0, Math.Min(bb.Max.Y, approvedZone.Max.Y) - Math.Max(bb.Min.Y, approvedZone.Min.Y));
            return (ix * iy) >= 0.45 * zoneArea;
        }

        void AddPolylineEdgeObstacles(Polyline pl, Matrix3d xform, string handle, string layer, string? blkName, bool fromExpanded)
        {
            int n = pl.NumberOfVertices;
            if (n < 2) return;
            int segs = pl.Closed ? n : n - 1;
            for (int i = 0; i < segs; i++)
            {
                var p1 = pl.GetPoint3dAt(i).TransformBy(xform);
                var p2 = pl.GetPoint3dAt((i + 1) % n).TransformBy(xform);
                var ebb = new BoundingBox3DDto
                {
                    Min = new Point3DDto { X = Math.Min(p1.X, p2.X), Y = Math.Min(p1.Y, p2.Y), Z = Math.Min(p1.Z, p2.Z) },
                    Max = new Point3DDto { X = Math.Max(p1.X, p2.X), Y = Math.Max(p1.Y, p2.Y), Z = Math.Max(p1.Z, p2.Z) }
                };
                if (Intersects2D(ebb, scanWindow))
                {
                    obstacles.Add(new PlacementObstacleDto
                    {
                        Handle = $"{handle}#edge{i}",
                        EntityType = "polyline_edge",
                        Layer = layer,
                        BlockName = blkName,
                        FromExpandedEnclosingBlock = fromExpanded,
                        Bounds = ebb
                    });
                }
            }
        }

        void ExpandEnclosingBlock(BlockReference br, Matrix3d parentTransform, int depth, string rootHandle, string rootBlkName)
        {
            if (depth > 4)
            {
                complete = false;
                warnings.Add($"Enclosing block '{rootBlkName}' ({rootHandle}) exceeded nesting depth 4.");
                return;
            }
            var combined = parentTransform * br.BlockTransform;
            // Protect all block AttributeReferences (title block labels, project info, etc.)
            foreach (ObjectId attId in br.AttributeCollection)
            {
                if (attId.IsErased) continue;
                if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference att && !att.Invisible)
                {
                    var abb = TryGetBounds(att);
                    if (abb is not null && Intersects2D(abb, scanWindow))
                    {
                        obstacles.Add(new PlacementObstacleDto
                        {
                            Handle = $"{rootHandle}:ATT:{att.Handle}",
                            EntityType = "attribute",
                            Layer = att.Layer,
                            BlockName = rootBlkName,
                            FromExpandedEnclosingBlock = true,
                            Bounds = abb
                        });
                    }
                }
            }

            var btrId = br.DynamicBlockTableRecord.IsValid ? br.DynamicBlockTableRecord : br.BlockTableRecord;
            if (!btrId.IsValid) return;
            var btr = (BlockTableRecord)tr.GetObject(btrId, OpenMode.ForRead);
            foreach (ObjectId cid in btr)
            {
                ctx.ThrowIfCancelledOrExpired();
                if (cid.IsErased) continue;
                if (obstacles.Count >= HardObstacleCap)
                {
                    complete = false;
                    warnings.Add($"Obstacle cap ({HardObstacleCap}) reached while expanding block '{rootBlkName}'.");
                    return;
                }
                if (tr.GetObject(cid, OpenMode.ForRead, false) is not Entity child || !child.Visible) continue;
                if (child is Xline or Ray) continue;
                if (IsZeroInkNonRenderingEntity(child, insideBlockDef: true)) continue;

                string childLayer = string.Equals(child.Layer, "0", StringComparison.OrdinalIgnoreCase) ? br.Layer : child.Layer;
                if (hiddenLayers.Contains(childLayer)) continue;
                if (child is BlockReference nestedBr && child is not Table)
                {
                    ExpandEnclosingBlock(nestedBr, combined, depth + 1, rootHandle, rootBlkName);
                    continue;
                }

                if (child is Polyline cpl)
                {
                    // Check transformed bounds of child polyline; if it encloses the whole approvedZone, emit its border edges!
                    var pts = new List<Point3d>(cpl.NumberOfVertices);
                    for (int vi = 0; vi < cpl.NumberOfVertices; vi++)
                        pts.Add(cpl.GetPoint3dAt(vi).TransformBy(combined));
                    var cbb = BoundsFromPoints(pts);
                    if (cbb is not null && Intersects2D(cbb, scanWindow))
                    {
                        if (ShouldExpandBlock(cbb))
                            AddPolylineEdgeObstacles(cpl, combined, $"{rootHandle}:{child.Handle}", childLayer, rootBlkName, true);
                        else
                            obstacles.Add(new PlacementObstacleDto
                            {
                                Handle = $"{rootHandle}:{child.Handle}",
                                EntityType = "polyline",
                                Layer = childLayer,
                                BlockName = rootBlkName,
                                FromExpandedEnclosingBlock = true,
                                Bounds = cbb
                            });
                    }
                    continue;
                }

                // General child entity: measure exact transformed clone or conservative 8-corner fallback;
                // if STILL unmeasurable, fail closed (complete=false) so placement cannot ignore a hidden obstacle!
                var cbbMeasured = TryMeasureChildConservative(child, combined, out var childFailReason);
                if (cbbMeasured is null)
                {
                    RecordUnmeasurableBlocking(
                        $"{rootHandle}:{child.Handle}",
                        child,
                        childLayer,
                        rootBlkName,
                        childFailReason ?? "Child entity GeometricExtents unavailable");
                }
                else if (Intersects2D(cbbMeasured, scanWindow))
                {
                    obstacles.Add(new PlacementObstacleDto
                    {
                        Handle = $"{rootHandle}:{child.Handle}",
                        EntityType = ClassifyEntityKindKey(child),
                        Layer = childLayer,
                        BlockName = rootBlkName,
                        FromExpandedEnclosingBlock = true,
                        Bounds = cbbMeasured
                    });
                }
            }
        }

        foreach (ObjectId oid in ms)
        {
            ctx.ThrowIfCancelledOrExpired();
            if (oid.IsErased) continue;
            totalScanned++;
            if (totalScanned > HardEntityCap)
            {
                complete = false;
                warnings.Add($"ModelSpace entity count exceeded hard scan cap ({HardEntityCap}); refusing incomplete placement.");
                break;
            }
            if (tr.GetObject(oid, OpenMode.ForRead, false) is not Entity ent || !ent.Visible) continue;
            if (hiddenLayers.Contains(ent.Layer)) continue;
            if (ent is Xline or Ray) continue;

            var handleStr = ent.Handle.ToString();
            if (excludeHandles.Contains(handleStr)) continue;
            if (IsZeroInkNonRenderingEntity(ent, insideBlockDef: false)) continue;

            var bb = TryGetBounds(ent);
            if (bb is null && ent is BlockReference brFallback && ent is not Table)
            {
                // AutoCAD br.GeometricExtents frequently throws on mirrored/non-uniformly scaled blocks (e.g., fixture blocks).
                // Recursively compute conservative WCS bounds from all visible children so real blocks are NEVER dropped!
                bb = TryMeasureBlockConservative(brFallback, Matrix3d.Identity, 1, out var brReason);
                if (bb is null)
                {
                    RecordUnmeasurableBlocking(
                        handleStr,
                        ent,
                        ent.Layer,
                        GetEffectiveBlockName(brFallback, tr),
                        brReason ?? "BlockReference children bounds unavailable");
                    continue;
                }
            }
            else if (bb is null)
            {
                // P0.3 Fail-Closed: visible non-empty entity with unknown geometric bounds could overlap the target sheet!
                RecordUnmeasurableBlocking(
                    handleStr,
                    ent,
                    ent.Layer,
                    null,
                    "Top-level visible entity GeometricExtents unavailable");
                continue;
            }

            if (!Intersects2D(bb, scanWindow)) continue;

            if (obstacles.Count >= HardObstacleCap)
            {
                complete = false;
                warnings.Add($"Obstacle count exceeded cap ({HardObstacleCap}) inside scan window; reduce approved_zone scope.");
                break;
            }

            // Enclosing frame handling: NEVER ignore an entire BlockReference (could contain logo/titleblock!).
            // Expand its child entities so outer border edges remain obstacles while empty interior is free and inner logos/text stay protected!
            if (ent is BlockReference br && ent is not Table && ShouldExpandBlock(bb))
            {
                string bname = GetEffectiveBlockName(br, tr);
                expandedBlocks.Add($"{handleStr} ({bname})");
                ExpandEnclosingBlock(br, Matrix3d.Identity, 1, handleStr, bname);
                continue;
            }

            // Enclosing standalone frame or large hollow room-outline Polyline (>= 500x500 mm, <= 64 verts):
            // emit its exact border edges instead of blocking its hollow interior as a solid box!
            if (ent is Polyline topPl &&
                (ShouldExpandBlock(bb) ||
                 (topPl.NumberOfVertices is >= 3 and <= 64 &&
                  (bb.Max.X - bb.Min.X) >= 500.0 && (bb.Max.Y - bb.Min.Y) >= 500.0)))
            {
                AddPolylineEdgeObstacles(topPl, Matrix3d.Identity, handleStr, ent.Layer, null, false);
                continue;
            }

            string? blockName = ent is BlockReference brInfo && ent is not Table ? GetEffectiveBlockName(brInfo, tr) : null;
            obstacles.Add(new PlacementObstacleDto
            {
                Handle = handleStr,
                EntityType = ClassifyEntityKindKey(ent),
                Layer = ent.Layer,
                BlockName = blockName,
                FromExpandedEnclosingBlock = false,
                Bounds = bb
            });
        }

        if (unmeasurable > 0)
        {
            var sample = string.Join(", ", unmeasurableEntities.Take(5).Select(u => $"{u.Handle}({u.EntityType}/{u.Layer})"));
            warnings.Add($"FAIL-CLOSED: {unmeasurable} potentially-affecting entity/entities had unmeasurable GeometricExtents [{sample}]; placement writes blocked.");
        }

        return new ScanPlacementObstaclesResultDto
        {
            OwnerSpace = "model_space",
            Units = MapUnits(db.Insunits),
            Complete = complete,
            TotalScannedEntities = totalScanned,
            UnmeasurableEntityCount = unmeasurable,
            UnmeasurableEntities = unmeasurableEntities,
            ExpandedEnclosingBlocks = expandedBlocks,
            Obstacles = obstacles,
            Warnings = warnings
        };
    }

    private static BoundingBox3DDto? ParseBounds(JsonElement elem)
    {
        if (!elem.TryGetProperty("min", out var minE) || !elem.TryGetProperty("max", out var maxE))
            return null;
        double minX = minE.GetProperty("x").GetDouble();
        double minY = minE.GetProperty("y").GetDouble();
        double minZ = minE.TryGetProperty("z", out var mz) && mz.ValueKind == JsonValueKind.Number ? mz.GetDouble() : 0.0;
        double maxX = maxE.GetProperty("x").GetDouble();
        double maxY = maxE.GetProperty("y").GetDouble();
        double maxZ = maxE.TryGetProperty("z", out var xz) && xz.ValueKind == JsonValueKind.Number ? xz.GetDouble() : 0.0;
        return new BoundingBox3DDto
        {
            Min = new Point3DDto { X = Math.Min(minX, maxX), Y = Math.Min(minY, maxY), Z = Math.Min(minZ, maxZ) },
            Max = new Point3DDto { X = Math.Max(minX, maxX), Y = Math.Max(minY, maxY), Z = Math.Max(minZ, maxZ) }
        };
    }

    private static string GetEffectiveBlockName(BlockReference br, Transaction tr)
    {
        try
        {
            var btrId = br.DynamicBlockTableRecord.IsValid ? br.DynamicBlockTableRecord : br.BlockTableRecord;
            if (btrId.IsValid && tr.GetObject(btrId, OpenMode.ForRead) is BlockTableRecord btr)
                return btr.Name;
        }
        catch { }
        return br.Name;
    }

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

    /// <summary>
    /// P1 Full-Dossier Read-Only Scanner: extracts texts, tables, dimensions, block summaries, and sheet frame
    /// candidates from the active drawing plus optional sibling reference `.dwg` files (via read-only
    /// side `Database.ReadDwgFile`, zero active-tab switching, zero DWG mutation).
    /// </summary>
    public static ScanDossierSheetsResultDto ScanDossierSheets(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var sw = Stopwatch.StartNew();
        var doc = router.RequireActiveDocument();
        var activeDb = doc.Database;
        string token = router.GetDrawingToken(activeDb);

        bool includeActive = !paramsElem.TryGetProperty("include_active_drawing", out var ia) || ia.ValueKind != JsonValueKind.False;
        int maxItems = paramsElem.TryGetProperty("max_items_per_drawing", out var mi) && mi.ValueKind == JsonValueKind.Number
            ? Math.Clamp(mi.GetInt32(), 500, 50_000) : 20_000;

        var refPaths = new List<string>();
        if (paramsElem.TryGetProperty("reference_dwg_paths", out var rpArr) && rpArr.ValueKind == JsonValueKind.Array)
        {
            foreach (var p in rpArr.EnumerateArray())
            {
                if (p.ValueKind == JsonValueKind.String && !string.IsNullOrWhiteSpace(p.GetString()))
                    refPaths.Add(p.GetString()!.Trim());
            }
        }

        var result = new ScanDossierSheetsResultDto { DrawingToken = token };

        if (includeActive)
        {
            using (doc.LockDocument())
            using (router.BeginDryRunReadOnly(activeDb))
            {
                string activeName = Path.GetFileName(doc.Name);
                string activeId = router.GetRevisionState(activeDb).DrawingId;
                result.Drawings.Add(ExtractDossierFromDatabase(activeDb, activeName, activeId, true, maxItems, ctx));
            }
        }

        foreach (var path in refPaths.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            ctx.ThrowIfCancelledOrExpired();
            if (!File.Exists(path) || !path.EndsWith(".dwg", StringComparison.OrdinalIgnoreCase))
            {
                result.Warnings.Add($"Reference DWG skipped (not found or non-.dwg): '{Path.GetFileName(path)}'.");
                continue;
            }
            try
            {
                using var sideDb = new Database(false, true);
                sideDb.ReadDwgFile(path, FileOpenMode.OpenForReadAndAllShare, true, string.Empty);
                string fileName = Path.GetFileName(path);
                string sideId = string.IsNullOrWhiteSpace(sideDb.FingerprintGuid)
                    ? fileName
                    : sideDb.FingerprintGuid;
                result.Drawings.Add(ExtractDossierFromDatabase(sideDb, fileName, sideId, false, maxItems, ctx));
            }
            catch (Exception ex)
            {
                result.Warnings.Add($"Failed to read reference DWG '{Path.GetFileName(path)}': {ex.Message}");
            }
        }

        sw.Stop();
        ctx.Timings.AutocadReadMs = sw.Elapsed.TotalMilliseconds;
        return result;
    }

    private static DossierDrawingScanDto ExtractDossierFromDatabase(
        Database db,
        string drawingName,
        string drawingId,
        bool isActive,
        int maxItems,
        RequestExecutionContext ctx)
    {
        var dto = new DossierDrawingScanDto
        {
            DrawingName = drawingName,
            DrawingId = drawingId,
            Units = MapUnits(db.Insunits),
            IsActiveDrawing = isActive
        };

        using var tr = db.TransactionManager.StartTransaction();
        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        var ms = (BlockTableRecord)tr.GetObject(bt[BlockTableRecord.ModelSpace], OpenMode.ForRead);
        var hiddenLayers = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        foreach (ObjectId lid in lt)
        {
            if (lid.IsErased) continue;
            if (tr.GetObject(lid, OpenMode.ForRead) is LayerTableRecord ltr && (ltr.IsOff || ltr.IsFrozen))
                hiddenLayers.Add(ltr.Name);
        }

        int totalEnts = 0;
        int collected = 0;
        foreach (ObjectId id in ms)
        {
            if (id.IsErased) continue;
            totalEnts++;
            if ((totalEnts & 511) == 0) ctx.ThrowIfCancelledOrExpired();
            if (collected >= maxItems) continue;

            if (tr.GetObject(id, OpenMode.ForRead, false) is not Entity ent) continue;
            if (hiddenLayers.Contains(ent.Layer)) continue;

            var bb = TryGetBounds(ent);
            string handle = ent.Handle.ToString();

            switch (ent)
            {
                case DBText dt:
                {
                    try
                    {
                        var txt = dt.TextString?.Trim() ?? string.Empty;
                        if (!string.IsNullOrEmpty(txt))
                        {
                            dto.Texts.Add(new DossierTextItemDto
                            {
                                Handle = handle,
                                Layer = ent.Layer,
                                Text = txt,
                                Position = ToDto(dt.Position),
                                Bounds = bb,
                                Height = dt.Height,
                                SourceKind = "text"
                            });
                            collected++;
                        }
                    }
                    catch { }
                    break;
                }
                case MText mt:
                {
                    try
                    {
                        var txt = (mt.Text ?? mt.Contents)?.Trim() ?? string.Empty;
                        if (!string.IsNullOrEmpty(txt))
                        {
                            dto.Texts.Add(new DossierTextItemDto
                            {
                                Handle = handle,
                                Layer = ent.Layer,
                                Text = txt,
                                Position = ToDto(mt.Location),
                                Bounds = bb,
                                Height = mt.TextHeight,
                                SourceKind = "mtext"
                            });
                            collected++;
                        }
                    }
                    catch { }
                    break;
                }
                case MLeader ml when ml.ContentType == ContentType.MTextContent:
                {
                    try
                    {
                        var mtxt = ml.MText;
                        var txt = mtxt?.Text?.Trim() ?? string.Empty;
                        if (!string.IsNullOrEmpty(txt))
                        {
                            dto.Texts.Add(new DossierTextItemDto
                            {
                                Handle = handle,
                                Layer = ent.Layer,
                                Text = txt,
                                Position = ToDto(ml.TextLocation),
                                Bounds = bb,
                                Height = mtxt?.TextHeight ?? 0.0,
                                SourceKind = "mleader"
                            });
                            collected++;
                        }
                    }
                    catch { }
                    break;
                }
                case Table tb:
                {
                    try
                    {
                        var rows = new List<List<string>>();
                        for (int r = 0; r < tb.Rows.Count; r++)
                        {
                            var row = new List<string>();
                            for (int c = 0; c < tb.Columns.Count; c++)
                            {
                                string cellTxt = string.Empty;
                                try { cellTxt = tb.Cells[r, c].TextString ?? string.Empty; } catch { }
                                row.Add(cellTxt.Trim());
                            }
                            rows.Add(row);
                        }
                        dto.Tables.Add(new DossierTableItemDto
                        {
                            Handle = handle,
                            Layer = ent.Layer,
                            Bounds = bb,
                            Cells = rows
                        });
                        collected++;
                    }
                    catch { }
                    break;
                }
                case Dimension dim:
                {
                    try
                    {
                        double meas = 0.0;
                        try
                        {
                            meas = dim.Measurement;
                        }
                        catch
                        {
                            if (bb is not null)
                                meas = Math.Max(bb.Max.X - bb.Min.X, bb.Max.Y - bb.Min.Y);
                        }
                        string? ov = null;
                        try
                        {
                            ov = string.IsNullOrWhiteSpace(dim.DimensionText) ? null : dim.DimensionText.Trim();
                        }
                        catch { }
                        dto.Dimensions.Add(new DossierDimItemDto
                        {
                            Handle = handle,
                            Layer = ent.Layer,
                            Bounds = bb,
                            Measurement = meas,
                            TextOverride = ov
                        });
                        collected++;
                    }
                    catch { }
                    break;
                }
                case Hatch ht when bb is not null && dto.Hatches.Count < 1500:
                {
                    try
                    {
                        double area = 0.0;
                        try { area = Math.Abs(ht.Area); } catch { }
                        if (area < 1.0)
                            area = Math.Abs((bb.Max.X - bb.Min.X) * (bb.Max.Y - bb.Min.Y));
                        string pat = ht.PatternName ?? string.Empty;
                        if (area >= 100000.0 && !string.IsNullOrWhiteSpace(pat))
                        {
                            dto.Hatches.Add(new DossierHatchItemDto
                            {
                                Handle = handle,
                                Layer = ent.Layer,
                                PatternName = pat.Trim(),
                                Area = area,
                                Bounds = bb
                            });
                        }
                    }
                    catch { }
                    break;
                }
                case Polyline pl when bb is not null:
                {
                    double w = bb.Max.X - bb.Min.X;
                    double h = bb.Max.Y - bb.Min.Y;
                    if (w >= 9000.0 && h >= 6000.0 && w <= 120000.0 && h <= 90000.0 && pl.NumberOfVertices >= 4 && pl.NumberOfVertices <= 8)
                    {
                        dto.FrameCandidates.Add(new DossierFrameCandidateDto
                        {
                            Handle = handle,
                            Layer = ent.Layer,
                            Bounds = bb
                        });
                    }
                    break;
                }
                case BlockReference br:
                {
                    string bname = GetEffectiveBlockName(br, tr);
                    if (bb is not null)
                    {
                        double w = bb.Max.X - bb.Min.X;
                        double h = bb.Max.Y - bb.Min.Y;
                        if (w >= 9000.0 && h >= 6000.0 && w <= 120000.0 && h <= 90000.0)
                        {
                            dto.FrameCandidates.Add(new DossierFrameCandidateDto
                            {
                                Handle = handle,
                                Layer = ent.Layer,
                                BlockName = bname,
                                Bounds = bb
                            });
                        }
                    }

                    var attrs = new Dictionary<string, string>();
                    foreach (ObjectId attId in br.AttributeCollection)
                    {
                        if (attId.IsErased) continue;
                        if (tr.GetObject(attId, OpenMode.ForRead, false) is AttributeReference ar)
                        {
                            var val = ar.TextString?.Trim() ?? string.Empty;
                            if (!string.IsNullOrEmpty(val))
                            {
                                attrs[ar.Tag] = val;
                                dto.Texts.Add(new DossierTextItemDto
                                {
                                    Handle = $"{handle}:{ar.Handle}",
                                    Layer = ar.Layer == "0" ? ent.Layer : ar.Layer,
                                    Text = val,
                                    Position = ToDto(ar.Position),
                                    Bounds = TryGetBounds(ar) ?? bb,
                                    Height = ar.Height,
                                    SourceKind = "block_attr",
                                    ParentBlockHandle = handle,
                                    ParentBlockName = bname
                                });
                            }
                        }
                    }

                    var childLayers = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    try
                    {
                        if (br.BlockTableRecord.IsValid && tr.GetObject(br.BlockTableRecord, OpenMode.ForRead) is BlockTableRecord btr && !btr.IsUnloaded)
                        {
                            int childCount = 0;
                            int childLimit = btr.IsFromExternalReference ? 6000 : 120;
                            var xf = br.BlockTransform;
                            foreach (ObjectId cid in btr)
                            {
                                if (cid.IsErased || ++childCount > childLimit) break;
                                if (tr.GetObject(cid, OpenMode.ForRead, false) is not Entity ce) continue;
                                childLayers.Add(ce.Layer);
                                if (ce is DBText cdt)
                                {
                                    var ct = cdt.TextString?.Trim() ?? string.Empty;
                                    if (!string.IsNullOrEmpty(ct))
                                    {
                                        var pos = cdt.Position.TransformBy(xf);
                                        var cbb = TryComputeFastBounds(cdt, xf) ?? bb;
                                        dto.Texts.Add(new DossierTextItemDto
                                        {
                                            Handle = $"{handle}:{cdt.Handle}",
                                            Layer = cdt.Layer == "0" ? ent.Layer : cdt.Layer,
                                            Text = ct,
                                            Position = ToDto(pos),
                                            Bounds = cbb,
                                            Height = cdt.Height * UniformScaleApprox(xf),
                                            SourceKind = btr.IsFromExternalReference ? "xref_text" : "nested_block_text",
                                            ParentBlockHandle = handle,
                                            ParentBlockName = bname
                                        });
                                    }
                                }
                                else if (ce is MText cmt)
                                {
                                    var ct = cmt.Text?.Trim() ?? string.Empty;
                                    if (!string.IsNullOrEmpty(ct))
                                    {
                                        var pos = cmt.Location.TransformBy(xf);
                                        var cbb = TryComputeFastBounds(cmt, xf) ?? bb;
                                        dto.Texts.Add(new DossierTextItemDto
                                        {
                                            Handle = $"{handle}:{cmt.Handle}",
                                            Layer = cmt.Layer == "0" ? ent.Layer : cmt.Layer,
                                            Text = ct,
                                            Position = ToDto(pos),
                                            Bounds = cbb,
                                            Height = cmt.TextHeight * UniformScaleApprox(xf),
                                            SourceKind = btr.IsFromExternalReference ? "xref_mtext" : "nested_block_text",
                                            ParentBlockHandle = handle,
                                            ParentBlockName = bname
                                        });
                                    }
                                }
                                else if (ce is BlockReference nestedBr && ce is not Table)
                                {
                                    // P0.5.5: Extract depth-2 nested titleblock attributes & texts inside sheet frame blocks
                                    var nestedName = GetEffectiveBlockName(nestedBr, tr);
                                    var nestedXf = xf.PreMultiplyBy(nestedBr.BlockTransform);
                                    foreach (ObjectId nAttId in nestedBr.AttributeCollection)
                                    {
                                        if (nAttId.IsErased) continue;
                                        if (tr.GetObject(nAttId, OpenMode.ForRead, false) is AttributeReference nar)
                                        {
                                            var nval = nar.TextString?.Trim() ?? string.Empty;
                                            if (!string.IsNullOrEmpty(nval))
                                            {
                                                var npos = nar.Position.TransformBy(xf);
                                                dto.Texts.Add(new DossierTextItemDto
                                                {
                                                    Handle = $"{handle}:{nestedBr.Handle}:{nar.Handle}",
                                                    Layer = nar.Layer == "0" ? ent.Layer : nar.Layer,
                                                    Text = nval,
                                                    Position = ToDto(npos),
                                                    Bounds = TryComputeFastBounds(nar, xf) ?? bb,
                                                    Height = nar.Height * UniformScaleApprox(xf),
                                                    SourceKind = "block_attr",
                                                    ParentBlockHandle = $"{handle}:{nestedBr.Handle}",
                                                    ParentBlockName = nestedName
                                                });
                                            }
                                        }
                                    }
                                    if (nestedBr.BlockTableRecord.IsValid && tr.GetObject(nestedBr.BlockTableRecord, OpenMode.ForRead) is BlockTableRecord nbtr && !nbtr.IsUnloaded)
                                    {
                                        int ncnt = 0;
                                        foreach (ObjectId ncid in nbtr)
                                        {
                                            if (ncid.IsErased || ++ncnt > 80) break;
                                            if (tr.GetObject(ncid, OpenMode.ForRead, false) is DBText ndt)
                                            {
                                                var nt = ndt.TextString?.Trim() ?? string.Empty;
                                                if (!string.IsNullOrEmpty(nt))
                                                {
                                                    dto.Texts.Add(new DossierTextItemDto
                                                    {
                                                        Handle = $"{handle}:{nestedBr.Handle}:{ndt.Handle}",
                                                        Layer = ndt.Layer == "0" ? ent.Layer : ndt.Layer,
                                                        Text = nt,
                                                        Position = ToDto(ndt.Position.TransformBy(nestedXf)),
                                                        Bounds = TryComputeFastBounds(ndt, nestedXf) ?? bb,
                                                        Height = ndt.Height * UniformScaleApprox(nestedXf),
                                                        SourceKind = "nested_block_text",
                                                        ParentBlockHandle = $"{handle}:{nestedBr.Handle}",
                                                        ParentBlockName = nestedName
                                                    });
                                                }
                                            }
                                            else if (tr.GetObject(ncid, OpenMode.ForRead, false) is MText nmt)
                                            {
                                                var nt = nmt.Text?.Trim() ?? string.Empty;
                                                if (!string.IsNullOrEmpty(nt))
                                                {
                                                    dto.Texts.Add(new DossierTextItemDto
                                                    {
                                                        Handle = $"{handle}:{nestedBr.Handle}:{nmt.Handle}",
                                                        Layer = nmt.Layer == "0" ? ent.Layer : nmt.Layer,
                                                        Text = nt,
                                                        Position = ToDto(nmt.Location.TransformBy(nestedXf)),
                                                        Bounds = TryComputeFastBounds(nmt, nestedXf) ?? bb,
                                                        Height = nmt.TextHeight * UniformScaleApprox(nestedXf),
                                                        SourceKind = "nested_block_text",
                                                        ParentBlockHandle = $"{handle}:{nestedBr.Handle}",
                                                        ParentBlockName = nestedName
                                                    });
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    catch { }

                    if (bb is not null)
                    {
                        double bw = bb.Max.X - bb.Min.X;
                        double bh = bb.Max.Y - bb.Min.Y;
                        if (Math.Max(bw, bh) >= 150.0 && Math.Max(bw, bh) <= 6000.0)
                        {
                            dto.Blocks.Add(new DossierBlockItemDto
                            {
                                Handle = handle,
                                BlockName = bname,
                                Layer = ent.Layer,
                                Bounds = bb,
                                ChildLayers = childLayers.Take(8).ToList(),
                                Attributes = attrs
                            });
                            collected++;
                        }
                    }
                    break;
                }
            }
        }

        dto.EntityCount = totalEnts;
        if (collected >= maxItems)
            dto.Warnings.Add($"Dossier scan reached max_items_per_drawing={maxItems} on '{drawingName}'.");
        tr.Commit();
        return dto;
    }

    private static double? UnitsToMmFactor(UnitsValue insunits) => insunits switch
    {
        UnitsValue.Millimeters => 1.0,
        UnitsValue.Centimeters => 10.0,
        UnitsValue.Meters => 1000.0,
        UnitsValue.Inches => 25.4,
        UnitsValue.Feet => 304.8,
        _ => null
    };

    /// <summary>
    /// Read-only inspection of user block definitions inside an external library DWG/DWT file
    /// without opening a new AutoCAD tab or modifying the active drawing.
    /// </summary>
    public static Dictionary<string, object?> InspectExternalDwgBlocks(
        DocumentRouter router,
        JsonElement paramsElem,
        RequestExecutionContext ctx)
    {
        ctx.ThrowIfCancelledOrExpired();
        var doc = router.RequireActiveDocument();
        var targetDb = doc.Database;

        string sourcePath = string.Empty;
        string? filter = null;
        int limit = 100;
        if (paramsElem.ValueKind == JsonValueKind.Object)
        {
            if (paramsElem.TryGetProperty("source_dwg_path", out var sp) && sp.ValueKind == JsonValueKind.String)
                sourcePath = (sp.GetString() ?? string.Empty).Trim();
            if (paramsElem.TryGetProperty("filter", out var fp) && fp.ValueKind == JsonValueKind.String)
            {
                var f = (fp.GetString() ?? string.Empty).Trim();
                if (!string.IsNullOrEmpty(f)) filter = f;
            }
            if (paramsElem.TryGetProperty("limit", out var lp) && lp.ValueKind == JsonValueKind.Number && lp.TryGetInt32(out var lv))
                limit = Math.Clamp(lv, 1, 500);
        }

        if (string.IsNullOrWhiteSpace(sourcePath))
            throw new BridgeException("INVALID_PARAMETERS", "inspect_external_dwg_blocks requires 'source_dwg_path'.");
        var ext = System.IO.Path.GetExtension(sourcePath);
        if (!string.Equals(ext, ".dwg", StringComparison.OrdinalIgnoreCase)
            && !string.Equals(ext, ".dwt", StringComparison.OrdinalIgnoreCase))
            throw new BridgeException("INVALID_PARAMETERS", $"source_dwg_path must be a .dwg or .dwt file (got '{ext}').");
        if (!System.IO.File.Exists(sourcePath))
            throw new BridgeException("INVALID_PARAMETERS", $"External DWG/DWT library file not found: '{sourcePath}'.");

        var existingTargetBlocks = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        using (doc.LockDocument())
        using (var ttr = targetDb.TransactionManager.StartTransaction())
        {
            var tbt = (BlockTable)ttr.GetObject(targetDb.BlockTableId, OpenMode.ForRead);
            foreach (ObjectId bid in tbt)
            {
                if (ttr.GetObject(bid, OpenMode.ForRead) is BlockTableRecord btr)
                    existingTargetBlocks.Add(btr.Name);
            }
            ttr.Commit();
        }

        var blocks = new List<Dictionary<string, object?>>();
        int totalUserBlocks = 0;
        int matchedTotal = 0;
        string sourceUnits;
        string targetUnits = MapUnits(targetDb.Insunits);
        double? suggestedScale = null;

        using (var extDb = new Database(false, true))
        {
            try
            {
                extDb.ReadDwgFile(sourcePath, FileOpenMode.OpenForReadAndAllShare, true, "");
            }
            catch (System.Exception ex)
            {
                throw new BridgeException("BRIDGE_ERROR", $"Failed to read external DWG '{sourcePath}': {ex.Message}");
            }

            sourceUnits = MapUnits(extDb.Insunits);
            var srcMm = UnitsToMmFactor(extDb.Insunits);
            var tgtMm = UnitsToMmFactor(targetDb.Insunits);
            if (srcMm.HasValue && tgtMm.HasValue && tgtMm.Value > 0.0)
                suggestedScale = Math.Round(srcMm.Value / tgtMm.Value, 6);

            using var tr = extDb.TransactionManager.StartTransaction();
            var bt = (BlockTable)tr.GetObject(extDb.BlockTableId, OpenMode.ForRead);
            foreach (ObjectId btrId in bt)
            {
                ctx.ThrowIfCancelledOrExpired();
                if (tr.GetObject(btrId, OpenMode.ForRead) is not BlockTableRecord btr)
                    continue;
                if (btr.IsLayout || btr.IsAnonymous || btr.IsFromExternalReference || btr.IsFromOverlayReference || btr.Name.StartsWith("*"))
                    continue;

                totalUserBlocks++;
                if (filter is not null && !btr.Name.Contains(filter, StringComparison.OrdinalIgnoreCase))
                    continue;

                matchedTotal++;
                if (blocks.Count >= limit)
                    continue;

                int entCount = 0;
                var attTags = new List<string>();
                foreach (ObjectId eid in btr)
                {
                    if (tr.GetObject(eid, OpenMode.ForRead) is Entity ent)
                    {
                        entCount++;
                        if (ent is AttributeDefinition ad && !string.IsNullOrWhiteSpace(ad.Tag))
                            attTags.Add(ad.Tag);
                    }
                }

                blocks.Add(new Dictionary<string, object?>
                {
                    ["name"] = btr.Name,
                    ["description"] = btr.Comments ?? string.Empty,
                    ["entity_count"] = entCount,
                    ["attribute_tags"] = attTags,
                    ["is_dynamic"] = btr.IsDynamicBlock,
                    ["already_exists_in_target"] = existingTargetBlocks.Contains(btr.Name)
                });
            }
            tr.Commit();
        }

        return new Dictionary<string, object?>
        {
            ["source_dwg_path"] = sourcePath,
            ["source_units"] = sourceUnits,
            ["target_units"] = targetUnits,
            ["suggested_scale"] = suggestedScale,
            ["total_user_blocks"] = totalUserBlocks,
            ["matched_blocks"] = matchedTotal,
            ["truncated"] = matchedTotal > blocks.Count,
            ["blocks"] = blocks
        };
    }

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
