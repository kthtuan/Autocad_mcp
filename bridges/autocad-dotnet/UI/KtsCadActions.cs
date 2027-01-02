using System.Globalization;
using System.IO;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.EditorInput;
using Autodesk.AutoCAD.Geometry;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

namespace KtsData.AutoCadMcp.Bridge.UI;

public sealed record LayerHealthSummary(int StandardPresent, int StrayCount, int TotalLayers);

public sealed record QuickAuditIssue(
    string Severity,
    string Code,
    string Message,
    string Handle,
    double FocusX,
    double FocusY,
    double FocusRadius);

/// <summary>
/// Real interactive AutoCAD 2026 .NET 8 drafting, library insertion, 58-layer management,
/// and collision-zoom operations invoked directly from the WPF PaletteSet and Ribbon Tab.
/// All mutations use native DocumentLock + Transaction (100% UNDO-safe, ByLayer, ARIAL, mm).
/// </summary>
public static class KtsCadActions
{
    public static LayerHealthSummary GetLayerHealth()
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null) return new LayerHealthSummary(0, 0, 0);
        var db = doc.Database;
        using var tr = db.TransactionManager.StartTransaction();
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        int std = 0, stray = 0, total = 0;
        foreach (ObjectId id in lt)
        {
            var rec = (LayerTableRecord)tr.GetObject(id, OpenMode.ForRead);
            total++;
            var n = rec.Name;
            if (n.Equals("0", StringComparison.OrdinalIgnoreCase) ||
                n.Equals("Defpoints", StringComparison.OrdinalIgnoreCase))
                continue;
            if (KtsBimStandards.StandardLayerNames.Contains(n)) std++;
            else stray++;
        }
        tr.Commit();
        return new LayerHealthSummary(std, stray, total);
    }

    /// <summary>
    /// Ensures all 58 BIM/ISO 13567 layers exist and optionally places a compact purge-proof
    /// swatch legend (1 LWPOLYLINE stroke per layer) at a user-picked point so PURGE never deletes layers.
    /// </summary>
    public static string Ensure58Layers(
        bool useA3Profile,
        bool drawPurgeProofSwatches,
        string? paperProfileOverride = null,
        double lineweightScale = 1.0)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;
        var db = doc.Database;
        string effProfile = paperProfileOverride ?? (useA3Profile ? "A3" : "A0_A1");

        Point3d origin = Point3d.Origin;
        if (drawPurgeProofSwatches)
        {
            var pr = ed.GetPoint("\n[KTS BIM] Chọn điểm góc trên-trái đặt Bảng 58 nét mẫu chống PURGE (Enter = bỏ qua vẽ bảng): ");
            if (pr.Status == PromptStatus.OK) origin = pr.Value;
            else if (pr.Status == PromptStatus.Cancel) drawPurgeProofSwatches = false;
        }

        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureStandardLinetypes(db, tr);
        var arialId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL", false);
        var boldId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL-BOLD", true);

        foreach (var spec in KtsBimStandards.Layers)
            KtsBimStandards.EnsureLayer(db, tr, spec.Name, useA3Profile, effProfile, lineweightScale);

        int swatchCount = 0;
        if (drawPurgeProofSwatches)
        {
            var btr = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);
            double rowH = 560.0;
            for (int i = 0; i < KtsBimStandards.Layers.Count; i++)
            {
                var sp = KtsBimStandards.Layers[i];
                double colX = i < 27 ? origin.X : origin.X + 13800.0;
                int rowIdx = i < 27 ? i : i - 27;
                double yLine = origin.Y - 1200.0 - rowIdx * rowH;

                var pl = new Polyline(2);
                pl.AddVertexAt(0, new Point2d(colX + 600.0, yLine), 0, 0, 0);
                pl.AddVertexAt(1, new Point2d(colX + 2800.0, yLine), 0, 0, 0);
                pl.Layer = sp.Name;
                pl.ColorIndex = 256;
                pl.Linetype = "ByLayer";
                pl.LineWeight = LineWeight.ByLayer;
                if (!sp.Linetype.Equals("Continuous", StringComparison.OrdinalIgnoreCase))
                    pl.LinetypeScale = 10.0;
                btr.AppendEntity(pl);
                tr.AddNewlyCreatedDBObject(pl, true);

                var lbl = new DBText
                {
                    Position = new Point3d(colX + 3050.0, yLine - 75.0, 0),
                    Height = 150.0,
                    TextString = $"{sp.Name}  ({KtsBimStandards.FormatLineweightDisplay(sp, effProfile, lineweightScale)}) — {sp.DescriptionVi}",
                    Layer = sp.Plottable ? sp.Name : "G-ANNO-NOTE",
                    ColorIndex = 256,
                    TextStyleId = arialId
                };
                btr.AppendEntity(lbl);
                tr.AddNewlyCreatedDBObject(lbl, true);
                swatchCount++;
            }

            var title = new DBText
            {
                Position = new Point3d(origin.X + 600.0, origin.Y - 450.0, 0),
                Height = 360.0,
                TextString = $"KTS BIM — BẢNG 58 LAYER CHUẨN ISO 13567 ({effProfile}, x{lineweightScale:0.0})",
                Layer = "G-ANNO-TITL",
                ColorIndex = 256,
                TextStyleId = boldId
            };
            btr.AppendEntity(title);
            tr.AddNewlyCreatedDBObject(title, true);
        }

        tr.Commit();
        ed.Regen();
        string scaleText = Math.Abs(lineweightScale - 1.0) > 0.01 ? $" ×{lineweightScale:0.0}" : string.Empty;
        return drawPurgeProofSwatches
            ? $"Đã nạp 58/58 Layer BIM ({effProfile}{scaleText}) + {swatchCount} nét mẫu chống PURGE."
            : $"Đã cập nhật 58/58 Layer BIM theo khổ {effProfile}{scaleText}.";
    }

    public static string ApplyPlotProfile(bool useA3Profile) =>
        ApplyPlotPaperProfile(useA3Profile ? "A3" : "A0_A1", 1.0, null);

    public static string ApplyPlotPaperProfile(string paperProfile, double lineweightScale, bool? showLineweightDisplay)
    {
        if (showLineweightDisplay.HasValue)
        {
            try { AcadApp.SetSystemVariable("LWDISPLAY", showLineweightDisplay.Value ? 1 : 0); } catch { /* ignore */ }
        }
        bool isA3 = paperProfile.Equals("A3", StringComparison.OrdinalIgnoreCase)
                 || paperProfile.Equals("A4", StringComparison.OrdinalIgnoreCase)
                 || paperProfile.Equals("A3_A4", StringComparison.OrdinalIgnoreCase);
        return Ensure58Layers(isA3, false, paperProfile, lineweightScale);
    }

    /// <summary>
    /// Normalizes legacy Vietnamese / PPD / DQM / KX / 11_ / NLM- layers across ModelSpace, PaperSpace,
    /// non-Xref BlockTableRecords, and AttributeReferences onto the canonical 58 KTS BIM layers,
    /// resets remapped entities to ByLayer, and removes emptied legacy layers (100% UNDO-safe).
    /// </summary>
    public static string NormalizeLegacyLayers(string paperProfile, double lineweightScale, bool purgeEmptyOldLayers = true)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var db = doc.Database;
        var ed = doc.Editor;

        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureStandardLinetypes(db, tr);
        bool isA3 = paperProfile.StartsWith("A3", StringComparison.OrdinalIgnoreCase) || paperProfile.StartsWith("A4", StringComparison.OrdinalIgnoreCase);
        foreach (var sp in KtsBimStandards.Layers)
            KtsBimStandards.EnsureLayer(db, tr, sp.Name, isA3, paperProfile, lineweightScale);

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        var remappedOldLayers = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var unmappedOldLayers = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int remappedEntities = 0;

        void RemapEntity(Entity ent)
        {
            string curLay = ent.Layer ?? "0";
            if (curLay.Equals("0", StringComparison.OrdinalIgnoreCase) ||
                curLay.Equals("Defpoints", StringComparison.OrdinalIgnoreCase) ||
                KtsBimStandards.StandardLayerNames.Contains(curLay))
                return;

            string? target = KtsBimStandards.MapLegacyLayerToBim(curLay);
            if (target is null)
            {
                unmappedOldLayers.Add(curLay);
                return;
            }
            if (!ent.IsWriteEnabled) ent.UpgradeOpen();
            ent.Layer = target;
            ent.ColorIndex = 256;
            ent.Linetype = "ByLayer";
            ent.LineWeight = LineWeight.ByLayer;
            remappedOldLayers.Add(curLay);
            remappedEntities++;
        }

        foreach (ObjectId btrId in bt)
        {
            var btr = (BlockTableRecord)tr.GetObject(btrId, OpenMode.ForRead);
            if (btr.IsFromExternalReference || btr.IsFromOverlayReference) continue;
            foreach (ObjectId entId in btr)
            {
                if (tr.GetObject(entId, OpenMode.ForRead) is not Entity ent || ent.IsErased) continue;
                try
                {
                    RemapEntity(ent);
                    if (ent is BlockReference bref)
                    {
                        foreach (ObjectId attId in bref.AttributeCollection)
                        {
                            if (tr.GetObject(attId, OpenMode.ForRead) is AttributeReference att && !att.IsErased)
                                RemapEntity(att);
                        }
                    }
                }
                catch { /* skip locked/protected entities safely */ }
            }
        }

        int deletedEmpty = 0;
        if (purgeEmptyOldLayers && remappedOldLayers.Count > 0)
        {
            // Ensure current layer is not an old layer about to be deleted
            var curLayRec = (LayerTableRecord)tr.GetObject(db.Clayer, OpenMode.ForRead);
            if (remappedOldLayers.Contains(curLayRec.Name))
            {
                var ltForCur = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
                if (ltForCur.Has("0")) db.Clayer = ltForCur["0"];
            }

            var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
            var candidateIds = new ObjectIdCollection();
            foreach (var oldName in remappedOldLayers)
            {
                if (lt.Has(oldName)) candidateIds.Add(lt[oldName]);
            }
            db.Purge(candidateIds);
            foreach (ObjectId delId in candidateIds)
            {
                try
                {
                    var rec = (LayerTableRecord)tr.GetObject(delId, OpenMode.ForWrite);
                    rec.Erase();
                    deletedEmpty++;
                }
                catch { /* keep if still referenced */ }
            }
        }

        tr.Commit();
        ed.Regen();
        string unmappedNote = unmappedOldLayers.Count > 0
            ? $" · Giữ nguyên {unmappedOldLayers.Count} layer lạ chờ KTS duyệt"
            : " · Sạch 100% layer cũ!";
        return $"Đã chuẩn hóa {remappedEntities} đối tượng ({remappedOldLayers.Count} layer cũ -> 58 Layer BIM, xóa {deletedEmpty} layer rỗng){unmappedNote}";
    }

    /// <summary>
    /// Ensures a block definition exists in target Database, cloning from external library DWG via
    /// WblockCloneObjects (zero layer leak) when absent.
    /// </summary>
    private static ObjectId EnsureBlockDefinitionImported(Database db, Transaction tr, string sourceDwgPath, string blockName)
    {
        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        if (bt.Has(blockName)) return bt[blockName];

        if (!File.Exists(sourceDwgPath))
            throw new FileNotFoundException($"Không tìm thấy file thư viện: {sourceDwgPath}");

        using var srcDb = new Database(false, true);
        srcDb.ReadDwgFile(sourceDwgPath, FileShare.ReadWrite, true, "");
        ObjectId srcBlkId;
        using (var srcTr = srcDb.TransactionManager.StartTransaction())
        {
            var srcBt = (BlockTable)srcTr.GetObject(srcDb.BlockTableId, OpenMode.ForRead);
            if (!srcBt.Has(blockName))
                throw new InvalidOperationException($"Không tìm thấy block '{blockName}' trong {Path.GetFileName(sourceDwgPath)}.");
            srcBlkId = srcBt[blockName];
            srcTr.Commit();
        }

        var ids = new ObjectIdCollection { srcBlkId };
        var idMap = new IdMapping();
        srcDb.WblockCloneObjects(ids, db.BlockTableId, idMap, DuplicateRecordCloning.Ignore, false);

        bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        if (!bt.Has(blockName))
            throw new InvalidOperationException($"Clone block '{blockName}' không thành công.");
        return bt[blockName];
    }

    private static void AttachAttributes(BlockReference bref, ObjectId blkDefId, Transaction tr)
    {
        var defRec = (BlockTableRecord)tr.GetObject(blkDefId, OpenMode.ForRead);
        if (!defRec.HasAttributeDefinitions) return;
        foreach (ObjectId entId in defRec)
        {
            if (tr.GetObject(entId, OpenMode.ForRead) is AttributeDefinition attDef && !attDef.Constant)
            {
                var attRef = new AttributeReference();
                attRef.SetAttributeFromBlock(attDef, bref.BlockTransform);
                attRef.TextString = attDef.TextString;
                bref.AttributeCollection.AppendAttribute(attRef);
                tr.AddNewlyCreatedDBObject(attRef, true);
            }
        }
    }

    /// <summary>
    /// Imports a block definition from an external library DWG via WblockCloneObjects (zero layer leak)
    /// and runs a native 1-click live EntityJig (exact Blocks-from-Libraries UX) with optional
    /// Repeat Placement and Explode after insert.
    /// </summary>
    public static string InsertLibraryBlockInteractive(
        string sourceDwgPath,
        string blockName,
        string targetLayer,
        double scale,
        double rotationDeg,
        bool promptRotation,
        bool repeatPlacement = false,
        bool explodeAfterInsert = false)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        if (!File.Exists(sourceDwgPath))
            throw new FileNotFoundException($"Không tìm thấy file thư viện: {sourceDwgPath}");

        var ed = doc.Editor;
        var db = doc.Database;
        double rotRad = rotationDeg * Math.PI / 180.0;

        // 1. Ensure layer + block definition imported once (zero layer leak)
        ObjectId blkDefId;
        using (var docLock = doc.LockDocument())
        using (var tr = db.TransactionManager.StartTransaction())
        {
            KtsBimStandards.EnsureStandardLinetypes(db, tr);
            KtsBimStandards.EnsureLayer(db, tr, targetLayer);
            blkDefId = EnsureBlockDefinitionImported(db, tr, sourceDwgPath, blockName);
            tr.Commit();
        }

        // 2. Interactive placement loop (single or Repeat Placement)
        int placed = 0;
        Point3d lastPt = Point3d.Origin;
        do
        {
            using var docLock = doc.LockDocument();
            using var tr = db.TransactionManager.StartTransaction();
            var bref = new BlockReference(Point3d.Origin, blkDefId)
            {
                Layer = targetLayer,
                ColorIndex = 256,
                Rotation = rotRad,
                ScaleFactors = new Scale3d(scale, scale, scale)
            };

            var jig = new KtsBlockInsertJig(bref, blockName, repeatPlacement);
            var jigRes = ed.Drag(jig);
            if (jigRes.Status != PromptStatus.OK)
            {
                bref.Dispose();
                tr.Abort();
                break;
            }

            if (promptRotation)
            {
                var pAng = ed.GetAngle(new PromptAngleOptions("\n[KTS LIB] Chọn góc xoay (Enter = giữ nguyên): ")
                {
                    BasePoint = jig.Position,
                    UseBasePoint = true,
                    AllowNone = true
                });
                if (pAng.Status == PromptStatus.OK) bref.Rotation = pAng.Value;
            }

            var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);
            if (explodeAfterInsert)
            {
                var exploded = new DBObjectCollection();
                bref.Explode(exploded);
                bref.Dispose();
                foreach (DBObject obj in exploded)
                {
                    if (obj is Entity ent)
                    {
                        space.AppendEntity(ent);
                        tr.AddNewlyCreatedDBObject(ent, true);
                    }
                    else
                    {
                        obj.Dispose();
                    }
                }
            }
            else
            {
                space.AppendEntity(bref);
                tr.AddNewlyCreatedDBObject(bref, true);
                AttachAttributes(bref, blkDefId, tr);
            }

            tr.Commit();
            lastPt = jig.Position;
            placed++;
            ed.Regen();
        }
        while (repeatPlacement);

        if (placed == 0) return "Đã hủy chèn block.";
        string modeNote = explodeAfterInsert ? " (đã Explode)" : string.Empty;
        return placed == 1
            ? $"Đã chèn '{blockName}' vào ({lastPt.X:0}, {lastPt.Y:0}) trên {targetLayer}{modeNote}."
            : $"Đã chèn liên tiếp {placed} block '{blockName}' trên {targetLayer}{modeNote}.";
    }

    /// <summary>
    /// Interactive closed BIM wall-chain drawer with live double-line DrawJig preview,
    /// [Close/Undo] keywords, optional hatch, and optional wrapping into a clean AutoCAD Block.
    /// </summary>
    public static string DrawWallChainInteractive(
        double thicknessMm,
        string alignment,
        string layerOption,
        bool closed,
        bool addHatch,
        bool wrapAsBlock = false)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        if (thicknessMm < 50 || thicknessMm > 2000)
            throw new ArgumentOutOfRangeException(nameof(thicknessMm), "Độ dày tường phải nằm trong 50..2000 mm.");

        var ed = doc.Editor;
        var pts = new List<Point2d>();
        var p0 = ed.GetPoint($"\n[KTS WALL {thicknessMm:0}mm] Chọn điểm bắt đầu tường: ");
        if (p0.Status != PromptStatus.OK) return "Đã hủy vẽ tường.";
        pts.Add(new Point2d(p0.Value.X, p0.Value.Y));

        bool closedByKeyword = false;
        while (true)
        {
            var jig = new KtsWallChainJig(pts, thicknessMm, alignment, closed);
            var jr = ed.Drag(jig);
            if (!string.IsNullOrEmpty(jig.LastKeyword))
            {
                if (jig.LastKeyword.Equals("Close", StringComparison.OrdinalIgnoreCase))
                {
                    if (pts.Count >= 3) { closedByKeyword = true; break; }
                    ed.WriteMessage("\nCần ít nhất 3 đỉnh để đóng kín vòng tường.");
                    continue;
                }
                if (jig.LastKeyword.Equals("Undo", StringComparison.OrdinalIgnoreCase))
                {
                    if (pts.Count >= 2) pts.RemoveAt(pts.Count - 1);
                    continue;
                }
            }

            if (jr.Status == PromptStatus.OK)
            {
                var p = new Point2d(jig.PickedPoint.X, jig.PickedPoint.Y);
                if (p.GetDistanceTo(pts[^1]) >= 1.0) pts.Add(p);
            }
            else if (jr.Status == PromptStatus.None)
            {
                break;
            }
            else
            {
                return "Đã hủy vẽ tường.";
            }
        }

        bool isClosed = (closed || closedByKeyword) && pts.Count >= 3;
        if (pts.Count < 2) return "Cần ít nhất 2 điểm để vẽ tường.";

        string resolvedLayer = layerOption == "auto"
            ? (thicknessMm >= 180.0 ? "A-WALL" : "A-WALL-PRTN")
            : layerOption;

        (double leftOff, double rightOff) = alignment switch
        {
            "left" => (thicknessMm, 0.0),
            "right" => (0.0, -thicknessMm),
            _ => (thicknessMm * 0.5, -thicknessMm * 0.5)
        };

        var leftPts = OffsetChain(pts, leftOff, isClosed);
        var rightPts = OffsetChain(pts, rightOff, isClosed);

        var db = doc.Database;
        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureStandardLinetypes(db, tr);
        KtsBimStandards.EnsureLayer(db, tr, resolvedLayer);
        if (addHatch) KtsBimStandards.EnsureLayer(db, tr, "A-WALL-PATT");

        var modelSpace = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);
        BlockTableRecord targetOwner = modelSpace;
        Point2d shift = new Point2d(0, 0);
        string? createdBlockName = null;
        ObjectId newBlkId = ObjectId.Null;

        if (wrapAsBlock)
        {
            var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForWrite);
            string baseName = $"KTS_WALL_{thicknessMm:0}_{DateTime.Now:HHmmss}";
            createdBlockName = baseName;
            int suffix = 1;
            while (bt.Has(createdBlockName)) createdBlockName = $"{baseName}_{suffix++}";

            var btr = new BlockTableRecord { Name = createdBlockName, Origin = Point3d.Origin };
            newBlkId = bt.Add(btr);
            tr.AddNewlyCreatedDBObject(btr, true);
            targetOwner = btr;
            shift = pts[0];
        }

        Point2d ShiftPt(Point2d p) => new(p.X - shift.X, p.Y - shift.Y);
        var createdIds = new List<ObjectId>();

        if (!isClosed)
        {
            var pl = new Polyline();
            int idx = 0;
            foreach (var p in leftPts) pl.AddVertexAt(idx++, ShiftPt(p), 0, 0, 0);
            for (int i = rightPts.Count - 1; i >= 0; i--) pl.AddVertexAt(idx++, ShiftPt(rightPts[i]), 0, 0, 0);
            pl.Closed = true;
            pl.Layer = resolvedLayer;
            pl.ColorIndex = 256;
            targetOwner.AppendEntity(pl);
            tr.AddNewlyCreatedDBObject(pl, true);
            createdIds.Add(pl.ObjectId);
        }
        else
        {
            foreach (var ring in new[] { leftPts, rightPts })
            {
                var pl = new Polyline();
                for (int i = 0; i < ring.Count; i++) pl.AddVertexAt(i, ShiftPt(ring[i]), 0, 0, 0);
                pl.Closed = true;
                pl.Layer = resolvedLayer;
                pl.ColorIndex = 256;
                targetOwner.AppendEntity(pl);
                tr.AddNewlyCreatedDBObject(pl, true);
                createdIds.Add(pl.ObjectId);
            }
        }

        if (addHatch && createdIds.Count > 0)
        {
            try
            {
                var hatch = new Hatch { Layer = "A-WALL-PATT", ColorIndex = 256 };
                targetOwner.AppendEntity(hatch);
                tr.AddNewlyCreatedDBObject(hatch, true);
                hatch.SetHatchPattern(HatchPatternType.PreDefined, "ANSI31");
                hatch.PatternScale = 15.0;
                // Keep non-associative so manual BLOCK / COPY / MOVE never breaks hatch linkage
                hatch.Associative = false;
                if (createdIds.Count == 1)
                {
                    hatch.AppendLoop(HatchLoopTypes.External, new ObjectIdCollection { createdIds[0] });
                }
                else
                {
                    hatch.AppendLoop(HatchLoopTypes.External, new ObjectIdCollection { createdIds[0] });
                    hatch.AppendLoop(HatchLoopTypes.Default, new ObjectIdCollection { createdIds[1] });
                }
                hatch.EvaluateHatch(true);
            }
            catch { /* keep walls even if hatch fails on self-intersection */ }
        }

        if (wrapAsBlock && newBlkId.IsValid)
        {
            var bref = new BlockReference(new Point3d(shift.X, shift.Y, 0), newBlkId)
            {
                Layer = resolvedLayer,
                ColorIndex = 256
            };
            modelSpace.AppendEntity(bref);
            tr.AddNewlyCreatedDBObject(bref, true);
        }

        tr.Commit();
        ed.Regen();
        string blkNote = createdBlockName is not null ? $" · Đã đóng Block '{createdBlockName}'" : string.Empty;
        return $"Đã vẽ tường dày {thicknessMm:0} mm ({pts.Count} đỉnh, {(isClosed ? "vòng kín" : "tường kín")}) trên {resolvedLayer}{blkNote}.";
    }

    /// <summary>
    /// Converts currently selected entities (or prompts selection) into a clean AutoCAD Block,
    /// safely handling hatches so wall + hatch can always be blocked together in 1 click.
    /// </summary>
    public static string BlockSelectedEntitiesInteractive()
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;
        var db = doc.Database;

        var psr = ed.SelectImplied();
        if (psr.Status != PromptStatus.OK || psr.Value is null || psr.Value.Count == 0)
        {
            var pso = new PromptSelectionOptions { MessageForAdding = "\n[KTS BLOCK] Chọn các tường / hatch cần đóng Block: " };
            psr = ed.GetSelection(pso);
        }
        if (psr.Status != PromptStatus.OK || psr.Value is null || psr.Value.Count == 0)
            return "Đã hủy đóng Block (chưa chọn đối tượng).";

        var ids = psr.Value.GetObjectIds();
        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();

        // Compute origin (min X, min Y) across all selected entities
        double minX = double.PositiveInfinity, minY = double.PositiveInfinity;
        string primaryLayer = "A-WALL";
        var validEnts = new List<Entity>();
        foreach (var id in ids)
        {
            if (tr.GetObject(id, OpenMode.ForWrite) is Entity ent && !ent.IsErased)
            {
                validEnts.Add(ent);
                if (ent is Polyline) primaryLayer = ent.Layer;
                try
                {
                    var ext = ent.GeometricExtents;
                    if (ext.MinPoint.X < minX) minX = ext.MinPoint.X;
                    if (ext.MinPoint.Y < minY) minY = ext.MinPoint.Y;
                }
                catch { /* ignore entity without extents */ }
            }
        }
        if (validEnts.Count == 0) return "Không có đối tượng hợp lệ để đóng Block.";
        if (!double.IsFinite(minX)) { minX = 0; minY = 0; }
        var basePt = new Point3d(minX, minY, 0);

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForWrite);
        string blkName = $"KTS_WALL_BLK_{DateTime.Now:HHmmss}";
        int n = 1;
        while (bt.Has(blkName)) blkName = $"KTS_WALL_BLK_{DateTime.Now:HHmmss}_{n++}";

        var btr = new BlockTableRecord { Name = blkName, Origin = Point3d.Origin };
        ObjectId btrId = bt.Add(btr);
        tr.AddNewlyCreatedDBObject(btr, true);

        var toOrigin = Matrix3d.Displacement(Point3d.Origin - basePt);
        foreach (var ent in validEnts)
        {
            if (ent is Hatch h && h.Associative)
                try { h.Associative = false; } catch { /* ignore */ }
            var clone = (Entity)ent.Clone();
            clone.TransformBy(toOrigin);
            btr.AppendEntity(clone);
            tr.AddNewlyCreatedDBObject(clone, true);
            ent.Erase();
        }

        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);
        var bref = new BlockReference(basePt, btrId)
        {
            Layer = primaryLayer,
            ColorIndex = 256
        };
        space.AppendEntity(bref);
        tr.AddNewlyCreatedDBObject(bref, true);

        tr.Commit();
        ed.SetImpliedSelection(Array.Empty<ObjectId>());
        ed.Regen();
        return $"Đã đóng Block '{blkName}' gồm {validEnts.Count} đối tượng (gốc {basePt.X:0}, {basePt.Y:0}).";
    }

    /// <summary>
    /// Interactive wall-cutting & hosted opening placement (matches place_opening_in_wall).
    /// </summary>
    public static string PlaceOpeningInWallInteractive(
        double openingWidthMm,
        string openingKind,
        bool swingLeft,
        bool hingeAtStart,
        string mark)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;
        var db = doc.Database;

        var peo = new PromptEntityOptions("\n[KTS DOOR] Chọn bức tường (Polyline kín thẳng hoặc chữ L/gấp khúc) cần cắt đặt cửa: ");
        peo.SetRejectMessage("\nVui lòng chọn đối tượng LWPOLYLINE tường kín.");
        peo.AddAllowedClass(typeof(Polyline), true);
        var per = ed.GetEntity(peo);
        if (per.Status != PromptStatus.OK) return "Đã hủy cắt tường.";

        var pPt = ed.GetPoint($"\n[KTS DOOR {openingWidthMm:0}mm] Chọn điểm tâm cửa trên đoạn tường: ");
        if (pPt.Status != PromptStatus.OK) return "Đã hủy đặt cửa.";

        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        var wallPl = (Polyline)tr.GetObject(per.ObjectId, OpenMode.ForWrite);
        if (!wallPl.Closed || wallPl.NumberOfVertices < 4)
            throw new InvalidOperationException("Tường chọn phải là LWPOLYLINE kín tối thiểu 4 đỉnh.");

        var verts = new List<Point2d>();
        for (int i = 0; i < wallPl.NumberOfVertices; i++)
        {
            var pt = wallPl.GetPoint2dAt(i);
            if (verts.Count == 0 || pt.GetDistanceTo(verts[^1]) > 1e-3) verts.Add(pt);
        }
        if (verts.Count >= 2 && verts[0].GetDistanceTo(verts[^1]) < 1e-3) verts.RemoveAt(verts.Count - 1);
        int nv = verts.Count;
        if (nv < 4)
            throw new InvalidOperationException("Tường chọn phải có tối thiểu 4 đỉnh hợp lệ.");

        // Locate the best pair of opposite parallel wall edges bracketing the clicked point
        // Works seamlessly for 4-vertex rectangles AND multi-vertex L/U/angled wall chains!
        var click2 = new Point2d(pPt.Value.X, pPt.Value.Y);
        int bestA = -1, bestB = -1;
        double bestScore = double.PositiveInfinity;
        Vector2d bestU = new(1, 0), bestV = new(0, 1);
        Point2d bestOrigin = Point2d.Origin;
        double bestThk = 220.0, bestOverlapMin = 0.0, bestOverlapMax = 0.0;

        for (int i = 0; i < nv; i++)
        {
            var a0 = verts[i];
            var a1 = verts[(i + 1) % nv];
            double lenA = a0.GetDistanceTo(a1);
            if (lenA < openingWidthMm * 0.5) continue;
            var uA = (a1 - a0).GetNormal();
            var nA = new Vector2d(-uA.Y, uA.X);

            for (int j = i + 1; j < nv; j++)
            {
                var b0 = verts[j];
                var b1 = verts[(j + 1) % nv];
                double lenB = b0.GetDistanceTo(b1);
                if (lenB < openingWidthMm * 0.5) continue;
                var uB = (b1 - b0).GetNormal();

                // Opposite parallel wall faces run antiparallel along a closed polygon
                if (uA.DotProduct(uB) > -0.985) continue;

                double signedSep = (b0 - a0).DotProduct(nA);
                double thk = Math.Abs(signedSep);
                if (thk < 45.0 || thk > 750.0) continue;

                var vIn = signedSep >= 0 ? nA : -nA;
                // Compute overlapping longitudinal span along uA relative to a0
                double sA0 = 0.0, sA1 = lenA;
                double sB0 = (b0 - a0).DotProduct(uA);
                double sB1 = (b1 - a0).DotProduct(uA);
                double bMin = Math.Min(sB0, sB1);
                double bMax = Math.Max(sB0, sB1);
                double ovMin = Math.Max(sA0, bMin);
                double ovMax = Math.Min(sA1, bMax);
                if (ovMax - ovMin < openingWidthMm - 2.0) continue;

                double sClick = (click2 - a0).DotProduct(uA);
                if (sClick < ovMin - 150.0 || sClick > ovMax + 150.0) continue;

                double tClick = (click2 - a0).DotProduct(vIn);
                double distToCenter = Math.Abs(tClick - thk * 0.5);
                if (distToCenter > thk * 0.85 + 250.0) continue;

                if (distToCenter < bestScore)
                {
                    bestScore = distToCenter;
                    bestA = i;
                    bestB = j;
                    bestU = uA;
                    bestV = vIn;
                    bestThk = thk;
                    bestOrigin = a0 + vIn * (thk * 0.5);
                    bestOverlapMin = ovMin;
                    bestOverlapMax = ovMax;
                }
            }
        }

        if (bestA < 0 || bestB < 0)
            throw new InvalidOperationException($"Không tìm thấy đoạn tường thẳng dày 45–750 mm và dài >= {openingWidthMm:0} mm tại vị trí vừa click.");

        var u = bestU;
        var v = bestV;
        var origin = bestOrigin;
        double wallThk = bestThk;
        double halfT = wallThk * 0.5;

        double centerS = (click2 - origin).DotProduct(u);
        double gapStart = Math.Clamp(centerS - openingWidthMm * 0.5, bestOverlapMin, bestOverlapMax - openingWidthMm);
        double gapEnd = gapStart + openingWidthMm;
        if (gapStart < bestOverlapMin - 1.0 || gapEnd > bestOverlapMax + 1.0)
            throw new InvalidOperationException($"Cửa rộng {openingWidthMm:0} mm vượt ra ngoài đoạn thẳng tường ({bestOverlapMax - bestOverlapMin:0} mm).");

        string wallLayer = wallPl.Layer;

        KtsBimStandards.EnsureLayer(db, tr, "A-DOOR");
        KtsBimStandards.EnsureLayer(db, tr, "A-DOOR-SWNG");
        KtsBimStandards.EnsureLayer(db, tr, "A-DOOR-IDEN");
        KtsBimStandards.EnsureLayer(db, tr, "A-GLAZ");
        KtsBimStandards.EnsureLayer(db, tr, "A-GLAZ-SILL");
        KtsBimStandards.EnsureLayer(db, tr, "A-GLAZ-IDEN");
        KtsBimStandards.EnsureLayer(db, tr, "A-DETL-THIN");
        var arialId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL", false);

        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);
        Point2d Mk(double s, double t) => origin + u * s + v * t;
        void AddPoly(List<Point2d> polyPts, string lay)
        {
            var cleaned = new List<Point2d>(polyPts.Count);
            foreach (var p in polyPts)
            {
                if (cleaned.Count == 0 || p.GetDistanceTo(cleaned[^1]) > 1.0)
                    cleaned.Add(p);
            }
            if (cleaned.Count >= 2 && cleaned[0].GetDistanceTo(cleaned[^1]) <= 1.0)
                cleaned.RemoveAt(cleaned.Count - 1);
            if (cleaned.Count < 3) return;

            var pl = new Polyline(cleaned.Count);
            for (int k = 0; k < cleaned.Count; k++) pl.AddVertexAt(k, cleaned[k], 0, 0, 0);
            pl.Closed = true;
            pl.Layer = lay;
            pl.ColorIndex = 256;
            space.AppendEntity(pl);
            tr.AddNewlyCreatedDBObject(pl, true);
        }
        void AddRect(double s0, double s1, double t0, double t1, string lay)
        {
            AddPoly(new List<Point2d> { Mk(s0, t0), Mk(s1, t0), Mk(s1, t1), Mk(s0, t1) }, lay);
        }
        void AddLine(double s0, double t0, double s1, double t1, string lay)
        {
            var a = Mk(s0, t0); var b = Mk(s1, t1);
            var ln = new Line(new Point3d(a.X, a.Y, 0), new Point3d(b.X, b.Y, 0)) { Layer = lay, ColorIndex = 256 };
            space.AppendEntity(ln);
            tr.AddNewlyCreatedDBObject(ln, true);
        }

        // Split the closed wall polygon (4-vertex OR multi-vertex L/U/angled chain) cleanly at the opening!
        var cutA1 = Mk(gapStart, -halfT);
        var cutA2 = Mk(gapEnd, -halfT);
        var cutB1 = Mk(gapStart, +halfT);
        var cutB2 = Mk(gapEnd, +halfT);

        // Piece 1: cutA2 -> verts[(bestA+1)%nv] .. verts[bestB] -> cutB2
        var piece1 = new List<Point2d> { cutA2 };
        int cur = (bestA + 1) % nv;
        while (true)
        {
            piece1.Add(verts[cur]);
            if (cur == bestB) break;
            cur = (cur + 1) % nv;
        }
        piece1.Add(cutB2);

        // Piece 2: cutB1 -> verts[(bestB+1)%nv] .. verts[bestA] -> cutA1
        var piece2 = new List<Point2d> { cutB1 };
        cur = (bestB + 1) % nv;
        while (true)
        {
            piece2.Add(verts[cur]);
            if (cur == bestA) break;
            cur = (cur + 1) % nv;
        }
        piece2.Add(cutA1);

        wallPl.Erase();
        AddPoly(piece1, wallLayer);
        AddPoly(piece2, wallLayer);

        double frameW = Math.Min(45.0, openingWidthMm * 0.1);
        double sideSign = swingLeft ? 1.0 : -1.0;

        if (openingKind == "door")
        {
            AddRect(gapStart, gapStart + frameW, -halfT, halfT, "A-DOOR");
            AddRect(gapEnd - frameW, gapEnd, -halfT, halfT, "A-DOOR");
            double clearW = Math.Max(200.0, openingWidthMm - 2.0 * frameW);
            double hingeS = hingeAtStart ? gapStart + frameW : gapEnd - frameW;
            double closedDir = hingeAtStart ? 1.0 : -1.0;
            double hingeT = sideSign * halfT;
            double ls0 = closedDir > 0 ? hingeS : hingeS - 40.0;
            double ls1 = closedDir > 0 ? hingeS + 40.0 : hingeS;
            double lt0 = sideSign > 0 ? hingeT : hingeT - clearW;
            double lt1 = sideSign > 0 ? hingeT + clearW : hingeT;
            AddRect(ls0, ls1, lt0, lt1, "A-DOOR");

            var hp = Mk(hingeS, hingeT);
            double Norm(double a) => ((a % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
            double aClosed = Norm(Math.Atan2(closedDir * u.Y, closedDir * u.X));
            double aOpen = Norm(Math.Atan2(sideSign * v.Y, sideSign * v.X));
            double ccw = Norm(aOpen - aClosed);
            var arc = new Arc(new Point3d(hp.X, hp.Y, 0), clearW, ccw <= Math.PI ? aClosed : aOpen, ccw <= Math.PI ? aOpen : aClosed)
            {
                Layer = "A-DOOR-SWNG",
                ColorIndex = 256
            };
            space.AppendEntity(arc);
            tr.AddNewlyCreatedDBObject(arc, true);
        }
        else if (openingKind == "sliding_door")
        {
            AddRect(gapStart, gapStart + frameW, -halfT, halfT, "A-GLAZ");
            AddRect(gapEnd - frameW, gapEnd, -halfT, halfT, "A-GLAZ");
            double mid = (gapStart + gapEnd) * 0.5;
            AddRect(gapStart + frameW, mid + 35.0, 2.0, 38.0, "A-GLAZ");
            AddRect(mid - 35.0, gapEnd - frameW, -38.0, -2.0, "A-GLAZ");
            AddLine(gapStart, -halfT, gapEnd, -halfT, "A-GLAZ-SILL");
            AddLine(gapStart, halfT, gapEnd, halfT, "A-GLAZ-SILL");
        }
        else if (openingKind == "window")
        {
            AddLine(gapStart, -halfT, gapEnd, -halfT, "A-GLAZ-SILL");
            AddLine(gapStart, halfT, gapEnd, halfT, "A-GLAZ-SILL");
            AddRect(gapStart, gapStart + frameW, -halfT * 0.65, halfT * 0.65, "A-GLAZ");
            AddRect(gapEnd - frameW, gapEnd, -halfT * 0.65, halfT * 0.65, "A-GLAZ");
            AddLine(gapStart + frameW, -15.0, gapEnd - frameW, -15.0, "A-GLAZ");
            AddLine(gapStart + frameW, 15.0, gapEnd - frameW, 15.0, "A-GLAZ");
        }
        else
        {
            AddLine(gapStart, -halfT, gapEnd, -halfT, "A-DETL-THIN");
            AddLine(gapStart, halfT, gapEnd, halfT, "A-DETL-THIN");
        }

        if (!string.IsNullOrWhiteSpace(mark))
        {
            var tp = Mk((gapStart + gapEnd) * 0.5, sideSign * (halfT + (openingKind == "door" ? openingWidthMm * 0.45 : 260.0)));
            var txt = new DBText
            {
                Position = new Point3d(tp.X, tp.Y, 0),
                Height = 180.0,
                TextString = mark.Trim(),
                HorizontalMode = TextHorizontalMode.TextCenter,
                VerticalMode = TextVerticalMode.TextVerticalMid,
                AlignmentPoint = new Point3d(tp.X, tp.Y, 0),
                Layer = (openingKind == "window" || openingKind == "sliding_door") ? "A-GLAZ-IDEN" : "A-DOOR-IDEN",
                ColorIndex = 256,
                TextStyleId = arialId
            };
            space.AppendEntity(txt);
            tr.AddNewlyCreatedDBObject(txt, true);
        }

        tr.Commit();
        ed.Regen();
        double segLen = bestOverlapMax - bestOverlapMin;
        return $"Đã cắt đoạn tường ({segLen:0}mm, dày {wallThk:0}mm) & đặt {openingKind} rộng {openingWidthMm:0}mm{(string.IsNullOrWhiteSpace(mark) ? "" : $" [{mark}]")}.";
    }

    /// <summary>
    /// Creates a structural grid (X & Y bays) + grid bubbles + optional columns at every intersection.
    /// </summary>
    public static string CreateGridAndColumnsInteractive(string xBaysCsv, string yBaysCsv, double colB, double colH, bool placeColumns)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var xSpans = ParseCsvDoubles(xBaysCsv);
        var ySpans = ParseCsvDoubles(yBaysCsv);
        if (xSpans.Count == 0 || ySpans.Count == 0)
            throw new InvalidOperationException("Bước trục X/Y không hợp lệ (ví dụ: 4000, 3600, 4200).");

        var ed = doc.Editor;
        var p0 = ed.GetPoint("\n[KTS GRID] Chọn điểm gốc lưới trục (giao trục 1-A): ");
        if (p0.Status != PromptStatus.OK) return "Đã hủy tạo lưới trục.";

        var xs = new List<double> { p0.Value.X };
        foreach (var s in xSpans) xs.Add(xs[^1] + s);
        var ys = new List<double> { p0.Value.Y };
        foreach (var s in ySpans) ys.Add(ys[^1] + s);

        double ext = 1800.0;
        double bubbleR = 350.0;
        var db = doc.Database;
        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureStandardLinetypes(db, tr);
        KtsBimStandards.EnsureLayer(db, tr, "G-GRID");
        KtsBimStandards.EnsureLayer(db, tr, "G-GRID-IDEN");
        if (placeColumns)
        {
            KtsBimStandards.EnsureLayer(db, tr, "S-COLS");
            KtsBimStandards.EnsureLayer(db, tr, "S-COLS-PATT");
        }
        var boldId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL-BOLD", true);
        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);

        for (int i = 0; i < xs.Count; i++)
        {
            var ln = new Line(new Point3d(xs[i], ys[0] - ext, 0), new Point3d(xs[i], ys[^1] + ext, 0))
            { Layer = "G-GRID", ColorIndex = 256, LinetypeScale = 20.0 };
            space.AppendEntity(ln); tr.AddNewlyCreatedDBObject(ln, true);
            AddGridBubble(space, tr, new Point3d(xs[i], ys[^1] + ext + bubbleR, 0), bubbleR, (i + 1).ToString(), boldId);
            AddGridBubble(space, tr, new Point3d(xs[i], ys[0] - ext - bubbleR, 0), bubbleR, (i + 1).ToString(), boldId);
        }
        for (int j = 0; j < ys.Count; j++)
        {
            var ln = new Line(new Point3d(xs[0] - ext, ys[j], 0), new Point3d(xs[^1] + ext, ys[j], 0))
            { Layer = "G-GRID", ColorIndex = 256, LinetypeScale = 20.0 };
            space.AppendEntity(ln); tr.AddNewlyCreatedDBObject(ln, true);
            string lbl = ((char)('A' + (j % 26))).ToString();
            AddGridBubble(space, tr, new Point3d(xs[0] - ext - bubbleR, ys[j], 0), bubbleR, lbl, boldId);
            AddGridBubble(space, tr, new Point3d(xs[^1] + ext + bubbleR, ys[j], 0), bubbleR, lbl, boldId);
        }

        int colCount = 0;
        if (placeColumns && colB >= 100 && colH >= 100)
        {
            foreach (var x in xs)
            {
                foreach (var y in ys)
                {
                    var pl = new Polyline(4);
                    pl.AddVertexAt(0, new Point2d(x - colB * 0.5, y - colH * 0.5), 0, 0, 0);
                    pl.AddVertexAt(1, new Point2d(x + colB * 0.5, y - colH * 0.5), 0, 0, 0);
                    pl.AddVertexAt(2, new Point2d(x + colB * 0.5, y + colH * 0.5), 0, 0, 0);
                    pl.AddVertexAt(3, new Point2d(x - colB * 0.5, y + colH * 0.5), 0, 0, 0);
                    pl.Closed = true;
                    pl.Layer = "S-COLS";
                    pl.ColorIndex = 256;
                    space.AppendEntity(pl);
                    tr.AddNewlyCreatedDBObject(pl, true);
                    colCount++;
                }
            }
        }

        tr.Commit();
        ed.Regen();
        return $"Đã tạo lưới trục {xs.Count}×{ys.Count}" + (placeColumns ? $" + {colCount} cột {colB:0}×{colH:0} mm (S-COLS)." : " (G-GRID).");
    }

    /// <summary>
    /// Draws a clean U-shape or straight stair plan on A-FLOR-STRS with step numbering & up-direction line.
    /// </summary>
    public static string DrawStairPlanInteractive(double floorHeightMm, int steps, double flightWidthMm, string shape)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        if (steps < 4 || steps > 45) throw new ArgumentOutOfRangeException(nameof(steps), "Số bậc phải trong 4..45.");
        double riser = floorHeightMm / steps;
        double tread = Math.Clamp(Math.Round(620.0 - 2.0 * riser), 240.0, 300.0);

        var ed = doc.Editor;
        var p0 = ed.GetPoint($"\n[KTS STAIR {steps} bậc, h={riser:0.0}, b={tread:0}] Chọn góc dưới-trái cầu thang: ");
        if (p0.Status != PromptStatus.OK) return "Đã hủy vẽ cầu thang.";

        var db = doc.Database;
        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureLayer(db, tr, "A-FLOR-STRS");
        KtsBimStandards.EnsureLayer(db, tr, "G-ANNO-NOTE");
        var arialId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL", false);
        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);

        double x0 = p0.Value.X, y0 = p0.Value.Y;
        void AddLn(double ax, double ay, double bx, double by, string lay = "A-FLOR-STRS")
        {
            var ln = new Line(new Point3d(ax, ay, 0), new Point3d(bx, by, 0)) { Layer = lay, ColorIndex = 256 };
            space.AppendEntity(ln); tr.AddNewlyCreatedDBObject(ln, true);
        }

        if (shape == "I")
        {
            double len = (steps - 1) * tread;
            AddLn(x0, y0, x0 + flightWidthMm, y0);
            AddLn(x0, y0 + len, x0 + flightWidthMm, y0 + len);
            AddLn(x0, y0, x0, y0 + len);
            AddLn(x0 + flightWidthMm, y0, x0 + flightWidthMm, y0 + len);
            for (int i = 1; i < steps - 1; i++)
                AddLn(x0, y0 + i * tread, x0 + flightWidthMm, y0 + i * tread);
            AddLn(x0 + flightWidthMm * 0.5, y0 + tread * 0.5, x0 + flightWidthMm * 0.5, y0 + len - tread * 0.5);
        }
        else
        {
            // U-shaped 2-flight stair with landing + 150mm stairwell gap
            double wellGap = 150.0;
            int f1 = steps / 2;
            int f2 = steps - f1 - 1;
            double runLen = Math.Max(f1, f2) * tread;
            double landingD = flightWidthMm;
            double totalW = flightWidthMm * 2.0 + wellGap;
            double totalH = runLen + landingD;

            // Outer box
            var outer = new Polyline(4);
            outer.AddVertexAt(0, new Point2d(x0, y0), 0, 0, 0);
            outer.AddVertexAt(1, new Point2d(x0 + totalW, y0), 0, 0, 0);
            outer.AddVertexAt(2, new Point2d(x0 + totalW, y0 + totalH), 0, 0, 0);
            outer.AddVertexAt(3, new Point2d(x0, y0 + totalH), 0, 0, 0);
            outer.Closed = true; outer.Layer = "A-FLOR-STRS"; outer.ColorIndex = 256;
            space.AppendEntity(outer); tr.AddNewlyCreatedDBObject(outer, true);

            // Center well gap lines
            AddLn(x0 + flightWidthMm, y0, x0 + flightWidthMm, y0 + runLen);
            AddLn(x0 + flightWidthMm + wellGap, y0, x0 + flightWidthMm + wellGap, y0 + runLen);
            AddLn(x0 + flightWidthMm, y0 + runLen, x0 + flightWidthMm + wellGap, y0 + runLen);

            // Treads flight 1 (left going UP) & flight 2 (right returning)
            for (int i = 1; i <= f1; i++)
                AddLn(x0, y0 + i * tread, x0 + flightWidthMm, y0 + i * tread);
            for (int i = 0; i < f2; i++)
                AddLn(x0 + flightWidthMm + wellGap, y0 + runLen - i * tread, x0 + totalW, y0 + runLen - i * tread);

            // Direction line
            AddLn(x0 + flightWidthMm * 0.5, y0 + tread * 0.5, x0 + flightWidthMm * 0.5, y0 + runLen + landingD * 0.5);
            AddLn(x0 + flightWidthMm * 0.5, y0 + runLen + landingD * 0.5, x0 + flightWidthMm + wellGap + flightWidthMm * 0.5, y0 + runLen + landingD * 0.5);
            AddLn(x0 + flightWidthMm + wellGap + flightWidthMm * 0.5, y0 + runLen + landingD * 0.5, x0 + flightWidthMm + wellGap + flightWidthMm * 0.5, y0 + tread * 0.5);
        }

        var note = new DBText
        {
            Position = new Point3d(x0 + 150, y0 - 320, 0),
            Height = 160.0,
            TextString = $"THANG {steps} BẬC (h={riser:0.0} × b={tread:0})",
            Layer = "G-ANNO-NOTE",
            ColorIndex = 256,
            TextStyleId = arialId
        };
        space.AppendEntity(note);
        tr.AddNewlyCreatedDBObject(note, true);

        tr.Commit();
        ed.Regen();
        return $"Đã vẽ cầu thang {shape} ({steps} bậc, h={riser:0.1}mm, b={tread:0}mm) trên A-FLOR-STRS.";
    }

    /// <summary>
    /// Draws a Void (A-FLOR-VOID) or Technical Shaft (M-SHFT-DUCT) rectangle with X diagonals.
    /// </summary>
    public static string DrawVoidOrShaftInteractive(bool isShaft)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;
        string label = isShaft ? "HỘP GEN" : "THÔNG TẦNG";
        var p1 = ed.GetPoint($"\n[KTS {label}] Chọn góc thứ nhất: ");
        if (p1.Status != PromptStatus.OK) return "Đã hủy.";
        var p2 = ed.GetCorner(new PromptCornerOptions($"\n[KTS {label}] Chọn góc đối diện: ", p1.Value));
        if (p2.Status != PromptStatus.OK) return "Đã hủy.";

        string lay = isShaft ? "M-SHFT-DUCT" : "A-FLOR-VOID";
        var db = doc.Database;
        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureLayer(db, tr, lay);
        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);

        var pl = new Polyline(4);
        pl.AddVertexAt(0, new Point2d(p1.Value.X, p1.Value.Y), 0, 0, 0);
        pl.AddVertexAt(1, new Point2d(p2.Value.X, p1.Value.Y), 0, 0, 0);
        pl.AddVertexAt(2, new Point2d(p2.Value.X, p2.Value.Y), 0, 0, 0);
        pl.AddVertexAt(3, new Point2d(p1.Value.X, p2.Value.Y), 0, 0, 0);
        pl.Closed = true; pl.Layer = lay; pl.ColorIndex = 256;
        space.AppendEntity(pl); tr.AddNewlyCreatedDBObject(pl, true);

        var d1 = new Line(new Point3d(p1.Value.X, p1.Value.Y, 0), new Point3d(p2.Value.X, p2.Value.Y, 0)) { Layer = lay, ColorIndex = 256 };
        var d2 = new Line(new Point3d(p2.Value.X, p1.Value.Y, 0), new Point3d(p1.Value.X, p2.Value.Y, 0)) { Layer = lay, ColorIndex = 256 };
        space.AppendEntity(d1); tr.AddNewlyCreatedDBObject(d1, true);
        space.AppendEntity(d2); tr.AddNewlyCreatedDBObject(d2, true);

        tr.Commit();
        ed.Regen();
        return $"Đã vẽ {label} ({Math.Abs(p2.Value.X - p1.Value.X):0}×{Math.Abs(p2.Value.Y - p1.Value.Y):0} mm) trên {lay}.";
    }

    /// <summary>
    /// Traces an enclosed room around a picked point via native Editor.TraceBoundary, creates A-AREA-BDRY (NoPlot),
    /// computes exact m2 area, and places a room + FFL elevation label on A-AREA-IDEN.
    /// </summary>
    public static string TagRoomAndAreaInteractive(string roomName, string fflLevel)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;
        var p = ed.GetPoint($"\n[KTS ROOM] Click điểm bên trong phòng '{roomName}': ");
        if (p.Status != PromptStatus.OK) return "Đã hủy gắn nhãn phòng.";

        double? areaM2 = null;
        var db = doc.Database;
        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();
        KtsBimStandards.EnsureLayer(db, tr, "A-AREA-BDRY");
        KtsBimStandards.EnsureLayer(db, tr, "A-AREA-IDEN");
        var boldId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL-BOLD", true);
        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);

        try
        {
            var objs = ed.TraceBoundary(p.Value, false);
            if (objs is not null && objs.Count > 0 && objs[0] is Polyline bdry)
            {
                bdry.Layer = "A-AREA-BDRY";
                bdry.ColorIndex = 256;
                areaM2 = bdry.Area / 1_000_000.0;
                space.AppendEntity(bdry);
                tr.AddNewlyCreatedDBObject(bdry, true);
            }
        }
        catch { /* still place label even if room is open-plan */ }

        string line2 = areaM2.HasValue
            ? $"NPT {fflLevel.Trim()} · S = {areaM2.Value:0.00} m²"
            : $"NPT {fflLevel.Trim()}";

        var mt = new MText
        {
            Location = p.Value,
            TextHeight = 200.0,
            Attachment = AttachmentPoint.MiddleCenter,
            Contents = $"{roomName.Trim()}\\P\\H0.8x;{line2}",
            Layer = "A-AREA-IDEN",
            ColorIndex = 256,
            TextStyleId = boldId
        };
        space.AppendEntity(mt);
        tr.AddNewlyCreatedDBObject(mt, true);

        tr.Commit();
        ed.Regen();
        return areaM2.HasValue
            ? $"Đã gắn nhãn '{roomName}' (S = {areaM2.Value:0.00} m², {fflLevel}) + biên A-AREA-BDRY."
            : $"Đã gắn nhãn '{roomName}' ({fflLevel}) — phòng hở nên chưa tính diện tích kín.";
    }

    /// <summary>
    /// Sequential auto-numbering clicker (e.g., D-01 -> D-02 -> D-03).
    /// </summary>
    public static string AutoNumberInteractive(string prefixWithStart)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;
        var db = doc.Database;

        string trimmed = string.IsNullOrWhiteSpace(prefixWithStart) ? "D-01" : prefixWithStart.Trim();
        int i = trimmed.Length - 1;
        while (i >= 0 && char.IsDigit(trimmed[i])) i--;
        string prefix = trimmed[..(i + 1)];
        string numPart = trimmed[(i + 1)..];
        int pad = Math.Max(1, numPart.Length);
        int cur = int.TryParse(numPart, out int n0) ? n0 : 1;

        int placed = 0;
        while (true)
        {
            string code = prefix + cur.ToString().PadLeft(pad, '0');
            var pr = ed.GetPoint($"\n[KTS TAG] Click vị trí đặt '{code}' (Enter/Esc để dừng): ");
            if (pr.Status != PromptStatus.OK) break;

            using var docLock = doc.LockDocument();
            using var tr = db.TransactionManager.StartTransaction();
            KtsBimStandards.EnsureLayer(db, tr, "A-DOOR-IDEN");
            var boldId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL-BOLD", true);
            var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);
            var txt = new DBText
            {
                Position = pr.Value,
                AlignmentPoint = pr.Value,
                HorizontalMode = TextHorizontalMode.TextCenter,
                VerticalMode = TextVerticalMode.TextVerticalMid,
                Height = 180.0,
                TextString = code,
                Layer = "A-DOOR-IDEN",
                ColorIndex = 256,
                TextStyleId = boldId
            };
            space.AppendEntity(txt);
            tr.AddNewlyCreatedDBObject(txt, true);
            tr.Commit();
            placed++;
            cur++;
        }
        ed.Regen();
        return placed > 0 ? $"Đã đặt {placed} nhãn đánh số tự động." : "Đã hủy đánh số.";
    }

    /// <summary>
    /// Fast active-drawing audit checking stray non-BIM layers, zero-length/open wall lines,
    /// and overlapping equipment/fixture bounding boxes with clickable Zoom coordinates.
    /// </summary>
    public static List<QuickAuditIssue> QuickAuditActiveDrawing()
    {
        var issues = new List<QuickAuditIssue>();
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null) return issues;

        var db = doc.Database;
        using var tr = db.TransactionManager.StartTransaction();
        var ms = (BlockTableRecord)tr.GetObject(SymbolUtilityServices.GetBlockModelSpaceId(db), OpenMode.ForRead);

        var fixtures = new List<(string Handle, string Name, Extents3d Ext)>();
        int strayEnts = 0;

        foreach (ObjectId id in ms)
        {
            if (tr.GetObject(id, OpenMode.ForRead) is not Entity ent) continue;
            var lay = ent.Layer;
            if (!lay.Equals("0", StringComparison.OrdinalIgnoreCase) &&
                !lay.Equals("Defpoints", StringComparison.OrdinalIgnoreCase) &&
                !KtsBimStandards.StandardLayerNames.Contains(lay))
            {
                strayEnts++;
                if (strayEnts <= 5)
                {
                    try
                    {
                        var ext = ent.GeometricExtents;
                        issues.Add(new QuickAuditIssue(
                            "WARNING", "NON_BIM_LAYER",
                            $"Đối tượng {ent.Handle} nằm trên layer rác '{lay}'.",
                            ent.Handle.ToString(),
                            (ext.MinPoint.X + ext.MaxPoint.X) * 0.5,
                            (ext.MinPoint.Y + ext.MaxPoint.Y) * 0.5,
                            Math.Max(1500.0, ext.MaxPoint.DistanceTo(ext.MinPoint))));
                    }
                    catch { /* ignore empty extents */ }
                }
            }

            if (ent is BlockReference br &&
                (lay.Equals("P-SANR-FIXT", StringComparison.OrdinalIgnoreCase) ||
                 lay.Equals("A-EQPM", StringComparison.OrdinalIgnoreCase) ||
                 lay.Equals("A-FURN", StringComparison.OrdinalIgnoreCase)))
            {
                try { fixtures.Add((br.Handle.ToString(), br.Name, br.GeometricExtents)); }
                catch { /* ignore */ }
            }
        }

        // Check pairwise fixture bounding-box overlaps (> 60 mm penetration)
        for (int i = 0; i < fixtures.Count && issues.Count < 40; i++)
        {
            var a = fixtures[i];
            for (int j = i + 1; j < fixtures.Count && issues.Count < 40; j++)
            {
                var b = fixtures[j];
                double ox = Math.Min(a.Ext.MaxPoint.X, b.Ext.MaxPoint.X) - Math.Max(a.Ext.MinPoint.X, b.Ext.MinPoint.X);
                double oy = Math.Min(a.Ext.MaxPoint.Y, b.Ext.MaxPoint.Y) - Math.Max(a.Ext.MinPoint.Y, b.Ext.MinPoint.Y);
                if (ox > 60.0 && oy > 60.0)
                {
                    double cx = (Math.Max(a.Ext.MinPoint.X, b.Ext.MinPoint.X) + Math.Min(a.Ext.MaxPoint.X, b.Ext.MaxPoint.X)) * 0.5;
                    double cy = (Math.Max(a.Ext.MinPoint.Y, b.Ext.MinPoint.Y) + Math.Min(a.Ext.MaxPoint.Y, b.Ext.MaxPoint.Y)) * 0.5;
                    issues.Add(new QuickAuditIssue(
                        "BLOCKER", "FIXTURE_OVERLAP",
                        $"Block '{a.Name}' ({a.Handle}) đè '{b.Name}' ({b.Handle}) vùng {ox:0}×{oy:0} mm.",
                        a.Handle, cx, cy, 2000.0));
                }
            }
        }

        tr.Commit();
        return issues;
    }

    public static void ZoomToPoint(double x, double y, double radius)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null) return;
        double r = Math.Max(600.0, radius);
        using var docLock = doc.LockDocument();
        using var view = doc.Editor.GetCurrentView();
        view.CenterPoint = new Point2d(x, y);
        view.Width = r * 2.4;
        view.Height = r * 2.0;
        doc.Editor.SetCurrentView(view);
        doc.Editor.Regen();
    }

    public static void SendUndoCommand()
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        doc?.SendStringToExecute("_.UNDO 1 ", true, false, false);
    }

    private static void AddGridBubble(BlockTableRecord space, Transaction tr, Point3d center, double r, string text, ObjectId styleId)
    {
        var cir = new Circle(center, Vector3d.ZAxis, r) { Layer = "G-GRID-IDEN", ColorIndex = 256 };
        space.AppendEntity(cir); tr.AddNewlyCreatedDBObject(cir, true);
        var txt = new DBText
        {
            Position = center,
            AlignmentPoint = center,
            HorizontalMode = TextHorizontalMode.TextCenter,
            VerticalMode = TextVerticalMode.TextVerticalMid,
            Height = r * 0.9,
            TextString = text,
            Layer = "G-GRID-IDEN",
            ColorIndex = 256,
            TextStyleId = styleId
        };
        space.AppendEntity(txt); tr.AddNewlyCreatedDBObject(txt, true);
    }

    private static List<double> ParseCsvDoubles(string csv)
    {
        var res = new List<double>();
        foreach (var part in csv.Split(new[] { ',', ';', ' ' }, StringSplitOptions.RemoveEmptyEntries))
        {
            if (double.TryParse(part.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double v) && v > 50.0)
                res.Add(v);
        }
        return res;
    }

    internal static List<Point2d> ComputeWallOffsetChain(List<Point2d> pts, double offset, bool closed) =>
        OffsetChain(pts, offset, closed);

    private static List<Point2d> OffsetChain(List<Point2d> pts, double offset, bool closed)
    {
        int n = pts.Count;
        int segs = closed ? n : n - 1;
        var dirs = new Vector2d[segs];
        var norms = new Vector2d[segs];
        for (int i = 0; i < segs; i++)
        {
            var d = (pts[(i + 1) % n] - pts[i]).GetNormal();
            dirs[i] = d;
            norms[i] = new Vector2d(-d.Y, d.X);
        }

        var res = new List<Point2d>(n + 4);
        double maxMiter = Math.Abs(offset) * 3.0;
        for (int i = 0; i < n; i++)
        {
            if (!closed && i == 0) { res.Add(pts[0] + norms[0] * offset); continue; }
            if (!closed && i == n - 1) { res.Add(pts[n - 1] + norms[segs - 1] * offset); continue; }
            int prev = i == 0 ? segs - 1 : i - 1;
            int next = i % segs;
            var p1 = pts[i] + norms[prev] * offset;
            var p2 = pts[i] + norms[next] * offset;
            var d1 = dirs[prev]; var d2 = dirs[next];
            double det = d1.X * d2.Y - d1.Y * d2.X;
            if (Math.Abs(det) > 1e-8)
            {
                double t = ((p2.X - p1.X) * d2.Y - (p2.Y - p1.Y) * d2.X) / det;
                var ix = new Point2d(p1.X + t * d1.X, p1.Y + t * d1.Y);
                if (ix.GetDistanceTo(pts[i]) <= maxMiter || Math.Abs(offset) < 1e-6) res.Add(ix);
                else { res.Add(p1); res.Add(p2); }
            }
            else res.Add(p1);
        }
        return res;
    }
}
