using System.IO;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.EditorInput;
using Autodesk.AutoCAD.Geometry;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

namespace KtsData.AutoCadMcp.Bridge.UI;

/// <summary>
/// Unified architectural wall-cutting & opening-placement engine supporting:
/// - Single closed LWPOLYLINE walls (4-vertex straight, L-shaped, U-shaped, angled chains)
/// - Concentric 2-ring closed room walls (outer + inner loops -> merges into 1 C-shaped closed polygon)
/// - BlockReference walls (e.g. KTS_WALL_* created with "Đóng Block tường" — edits cleanly in place!)
/// - Automatic A-WALL-PATT hatch detection, removal, and re-hatching of all cut wall pieces
/// - Non-exploded KTS Standard Door/Window Block generation AND real Library / Dynamic Block insertion
///   with automatic rotation alignment and Dynamic Width/Thickness property adjustment (preserving all grips!).
/// </summary>
public static class KtsWallOpeningEngine
{
    private sealed record WallLegMatch(
        bool IsTwoRing,
        bool ReversePolyB,
        int EdgeA,
        int EdgeB,
        Vector2d U,
        Vector2d V,
        Point2d Origin,
        double Thickness,
        double OverlapMin,
        double OverlapMax,
        double DistScore);

    private sealed record HatchSpec(string PatternName, double PatternScale);

    /// <summary>
    /// Interactive command: prompts user to pick a wall (Polyline OR BlockReference wall) and opening center,
    /// cuts the wall + re-hatches cleanly, and places either a non-exploded KTS Block or a Library/Dynamic Block.
    /// </summary>
    public static string PlaceOpeningInteractive(
        double openingWidthMm,
        string openingKind,
        bool swingLeft,
        bool hingeAtStart,
        string mark,
        string? libraryDwgPath = null,
        string? libraryBlockName = null)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument
            ?? throw new InvalidOperationException("Chưa có bản vẽ AutoCAD nào đang mở.");
        var ed = doc.Editor;

        var peo = new PromptEntityOptions("\n[KTS DOOR] Chọn tường (Polyline kín hoặc Block tường KTS_WALL) cần cắt đặt cửa: ");
        peo.SetRejectMessage("\nVui lòng chọn Polyline tường kín hoặc Block tường (KTS_WALL_*).");
        peo.AddAllowedClass(typeof(Polyline), true);
        peo.AddAllowedClass(typeof(BlockReference), true);
        var per = ed.GetEntity(peo);
        if (per.Status != PromptStatus.OK) return "Đã hủy cắt tường.";

        var pPt = ed.GetPoint($"\n[KTS DOOR {openingWidthMm:0}mm] Chọn điểm tâm cửa trên đoạn tường: ");
        if (pPt.Status != PromptStatus.OK) return "Đã hủy đặt cửa.";

        return CutSpecificWallAndPlaceOpening(
            doc, per.ObjectId, pPt.Value, openingWidthMm, openingKind,
            swingLeft, hingeAtStart, mark, libraryDwgPath, libraryBlockName);
    }

    /// <summary>
    /// Auto-detects if a clicked point (e.g. when placing a door block from Tab 1 Library) lands on a host wall
    /// (Polyline or BlockReference wall). If found, cuts the wall, re-hatches, aligns rotation, and places the block!
    /// Returns null if no host wall exists near clickPt (caller falls back to normal block placement).
    /// </summary>
    public static string? TryAutoCutWallAndPlaceLibraryBlock(
        Autodesk.AutoCAD.ApplicationServices.Document doc,
        Point3d clickPt,
        string libraryDwgPath,
        string libraryBlockName,
        string targetLayer,
        double userScale)
    {
        var db = doc.Database;
        ObjectId hostId = ObjectId.Null;
        double nominalWidth = 900.0;

        using (var docLock = doc.LockDocument())
        using (var tr = db.TransactionManager.StartTransaction())
        {
            // Estimate opening width from the library block's native extents (scaled by userScale)
            try
            {
                ObjectId blkId = KtsCadActions.EnsureBlockDefinitionImportedPublic(db, tr, libraryDwgPath, libraryBlockName);
                var (bw, _) = MeasureBlockNativeSpan(db, tr, blkId);
                if (bw >= 300.0 && bw <= 6000.0)
                    nominalWidth = Math.Round(bw * Math.Max(userScale, 0.01));
            }
            catch { /* keep 900 mm fallback */ }

            hostId = FindHostWallNearPoint(db, tr, new Point2d(clickPt.X, clickPt.Y), nominalWidth);
            tr.Commit();
        }

        if (hostId.IsNull) return null;

        string inferredKind = targetLayer.Equals("A-GLAZ", StringComparison.OrdinalIgnoreCase) ? "window" : "door";
        return CutSpecificWallAndPlaceOpening(
            doc, hostId, clickPt, nominalWidth, inferredKind,
            swingLeft: true, hingeAtStart: true, mark: string.Empty,
            libraryDwgPath: libraryDwgPath, libraryBlockName: libraryBlockName,
            fallbackLayer: targetLayer);
    }

    private static ObjectId FindHostWallNearPoint(Database db, Transaction tr, Point2d clickPt, double openingWidth)
    {
        var space = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForRead);
        double bestDist = double.PositiveInfinity;
        ObjectId bestId = ObjectId.Null;

        foreach (ObjectId id in space)
        {
            if (tr.GetObject(id, OpenMode.ForRead) is not Entity ent || ent.IsErased) continue;
            try
            {
                var ext = ent.GeometricExtents;
                if (clickPt.X < ext.MinPoint.X - 350 || clickPt.X > ext.MaxPoint.X + 350 ||
                    clickPt.Y < ext.MinPoint.Y - 350 || clickPt.Y > ext.MaxPoint.Y + 350)
                    continue;
            }
            catch { continue; }

            if (ent is Polyline pl && pl.Closed && pl.NumberOfVertices >= 4 && IsWallLayer(pl.Layer))
            {
                var verts = ExtractCleanVerts(pl);
                var m = FindSinglePolyWallLeg(verts, clickPt, Math.Min(openingWidth, 500.0));
                if (m is not null && m.DistScore < bestDist)
                {
                    bestDist = m.DistScore;
                    bestId = id;
                }
                else
                {
                    // Check concentric companion ring in ModelSpace
                    var mate = FindConcentricPartnerRing(space, tr, pl);
                    if (mate is not null)
                    {
                        var m2 = FindTwoRingWallLeg(verts, ExtractCleanVerts(mate), clickPt, Math.Min(openingWidth, 500.0));
                        if (m2 is not null && m2.DistScore < bestDist)
                        {
                            bestDist = m2.DistScore;
                            bestId = id;
                        }
                    }
                }
            }
            else if (ent is BlockReference br &&
                     (IsWallLayer(br.Layer) || br.Name.StartsWith("KTS_WALL", StringComparison.OrdinalIgnoreCase)))
            {
                var inv = br.BlockTransform.Inverse();
                var localClick3 = new Point3d(clickPt.X, clickPt.Y, 0).TransformBy(inv);
                var localClick = new Point2d(localClick3.X, localClick3.Y);
                var btr = (BlockTableRecord)tr.GetObject(br.BlockTableRecord, OpenMode.ForRead);
                var wallPolys = CollectWallPolylines(btr, tr);
                var m = FindBestWallLegInPolys(wallPolys, localClick, Math.Min(openingWidth, 500.0), out _, out _);
                if (m is not null && m.DistScore < bestDist)
                {
                    bestDist = m.DistScore;
                    bestId = id;
                }
            }
        }

        return bestId;
    }

    private static string CutSpecificWallAndPlaceOpening(
        Autodesk.AutoCAD.ApplicationServices.Document doc,
        ObjectId hostEntityId,
        Point3d clickPtWorld,
        double openingWidthMm,
        string openingKind,
        bool swingLeft,
        bool hingeAtStart,
        string mark,
        string? libraryDwgPath,
        string? libraryBlockName,
        string? fallbackLayer = null)
    {
        var db = doc.Database;
        var ed = doc.Editor;

        using var docLock = doc.LockDocument();
        using var tr = db.TransactionManager.StartTransaction();

        var hostEnt = (Entity)tr.GetObject(hostEntityId, OpenMode.ForWrite);
        var modelSpace = (BlockTableRecord)tr.GetObject(db.CurrentSpaceId, OpenMode.ForWrite);

        BlockTableRecord wallOwnerSpace;
        Matrix3d wallToWorld = Matrix3d.Identity;
        Point2d clickLocal;
        List<Polyline> candidatePolys;
        bool isWallBlock = false;
        string? wallBlockName = null;

        if (hostEnt is BlockReference wallBr)
        {
            isWallBlock = true;
            wallToWorld = wallBr.BlockTransform;
            wallOwnerSpace = (BlockTableRecord)tr.GetObject(wallBr.BlockTableRecord, OpenMode.ForWrite);
            wallBlockName = wallOwnerSpace.Name;
            var local3 = clickPtWorld.TransformBy(wallToWorld.Inverse());
            clickLocal = new Point2d(local3.X, local3.Y);
            candidatePolys = CollectWallPolylines(wallOwnerSpace, tr);
            if (candidatePolys.Count == 0)
                throw new InvalidOperationException($"Block '{wallBlockName}' không chứa Polyline tường kín nào để cắt.");
        }
        else if (hostEnt is Polyline pickedPl)
        {
            if (!pickedPl.Closed || pickedPl.NumberOfVertices < 4)
                throw new InvalidOperationException("Tường chọn phải là LWPOLYLINE kín tối thiểu 4 đỉnh.");
            wallOwnerSpace = modelSpace;
            clickLocal = new Point2d(clickPtWorld.X, clickPtWorld.Y);
            candidatePolys = new List<Polyline> { pickedPl };
            var partner = FindConcentricPartnerRing(modelSpace, tr, pickedPl);
            if (partner is not null) candidatePolys.Add(partner);
        }
        else
        {
            throw new InvalidOperationException("Đối tượng chọn không phải tường Polyline hoặc Block tường.");
        }

        // 1. Find the exact straight wall leg (single polyline OR 2-ring concentric room wall)
        var match = FindBestWallLegInPolys(candidatePolys, clickLocal, openingWidthMm, out Polyline? polyA, out Polyline? polyB);
        if (match is null || polyA is null)
            throw new InvalidOperationException(
                $"Không tìm thấy đoạn tường thẳng dày 45–750 mm và dài >= {openingWidthMm:0} mm tại vị trí vừa click.");

        double centerS = (clickLocal - match.Origin).DotProduct(match.U);
        double gapStart = Math.Clamp(centerS - openingWidthMm * 0.5, match.OverlapMin, match.OverlapMax - openingWidthMm);
        double gapEnd = gapStart + openingWidthMm;
        if (gapStart < match.OverlapMin - 1.0 || gapEnd > match.OverlapMax + 1.0)
            throw new InvalidOperationException($"Cửa rộng {openingWidthMm:0} mm vượt ra ngoài đoạn thẳng tường ({match.OverlapMax - match.OverlapMin:0} mm).");

        string wallLayer = polyA.Layer;
        double halfT = match.Thickness * 0.5;
        Point2d MkLocal(double s, double t) => match.Origin + match.U * s + match.V * t;

        // 2. Detect existing wall hatch pattern/scale BEFORE erasing host wall(s)
        var oldPolysToErase = new List<Polyline> { polyA };
        if (polyB is not null && polyB.ObjectId != polyA.ObjectId) oldPolysToErase.Add(polyB);
        HatchSpec? oldHatchSpec = RemoveOverlappingWallHatches(wallOwnerSpace, tr, oldPolysToErase);

        // 3. Build resulting cut wall polygon(s)
        var newWallPolyIds = new List<ObjectId>();
        var cutA1 = MkLocal(gapStart, -halfT);
        var cutA2 = MkLocal(gapEnd, -halfT);
        var cutB1 = MkLocal(gapStart, +halfT);
        var cutB2 = MkLocal(gapEnd, +halfT);

        if (!match.IsTwoRing)
        {
            var verts = ExtractCleanVerts(polyA);
            int nv = verts.Count;

            // Piece 1: cutA2 -> verts[(EdgeA+1)%nv] .. verts[EdgeB] -> cutB2
            var piece1 = new List<Point2d> { cutA2 };
            int cur = (match.EdgeA + 1) % nv;
            while (true)
            {
                piece1.Add(verts[cur]);
                if (cur == match.EdgeB) break;
                cur = (cur + 1) % nv;
            }
            piece1.Add(cutB2);

            // Piece 2: cutB1 -> verts[(EdgeB+1)%nv] .. verts[EdgeA] -> cutA1
            var piece2 = new List<Point2d> { cutB1 };
            cur = (match.EdgeB + 1) % nv;
            while (true)
            {
                piece2.Add(verts[cur]);
                if (cur == match.EdgeA) break;
                cur = (cur + 1) % nv;
            }
            piece2.Add(cutA1);

            if (AddCleanClosedPoly(wallOwnerSpace, tr, piece1, wallLayer) is ObjectId id1 && !id1.IsNull)
                newWallPolyIds.Add(id1);
            if (AddCleanClosedPoly(wallOwnerSpace, tr, piece2, wallLayer) is ObjectId id2 && !id2.IsNull)
                newWallPolyIds.Add(id2);
        }
        else
        {
            // Two concentric closed rings (outer + inner room loop):
            // Cutting one opening merges them into ONE continuous C-shaped closed wall polygon!
            // EdgeA runs along +U on polyA (vertsA[EdgeA] -> vertsA[(EdgeA+1)%nA]).
            // EdgeB runs along -U on polyB (vertsB[EdgeB] -> vertsB[(EdgeB+1)%nB]).
            var vertsA = ExtractCleanVerts(polyA);
            var vertsB = ExtractCleanVerts(polyB!);
            if (match.ReversePolyB) vertsB.Reverse();
            int nA = vertsA.Count, nB = vertsB.Count;

            var merged = new List<Point2d>(nA + nB + 4) { cutA2 };
            int cur = (match.EdgeA + 1) % nA;
            while (true)
            {
                merged.Add(vertsA[cur]);
                if (cur == match.EdgeA) break;
                cur = (cur + 1) % nA;
            }
            merged.Add(cutA1);
            merged.Add(cutB1);
            cur = (match.EdgeB + 1) % nB;
            while (true)
            {
                merged.Add(vertsB[cur]);
                if (cur == match.EdgeB) break;
                cur = (cur + 1) % nB;
            }
            merged.Add(cutB2);

            if (AddCleanClosedPoly(wallOwnerSpace, tr, merged, wallLayer) is ObjectId idM && !idM.IsNull)
                newWallPolyIds.Add(idM);
        }

        // Erase old unbroken wall polyline(s)
        foreach (var oldPl in oldPolysToErase)
        {
            if (!oldPl.IsWriteEnabled) oldPl.UpgradeOpen();
            oldPl.Erase();
        }

        // 4. Re-hatch every resulting cut wall piece cleanly using the exact original hatch pattern & scale
        if (oldHatchSpec is not null && newWallPolyIds.Count > 0)
        {
            KtsBimStandards.EnsureLayer(db, tr, "A-WALL-PATT");
            foreach (var wId in newWallPolyIds)
            {
                CreateWallHatch(wallOwnerSpace, tr, new[] { wId }, oldHatchSpec.PatternName, oldHatchSpec.PatternScale);
            }
        }

        // 5. Compute opening placement coordinate & rotation in WorldSpace (ModelSpace)
        double midS = (gapStart + gapEnd) * 0.5;
        var midLocal3 = new Point3d(MkLocal(midS, 0.0).X, MkLocal(midS, 0.0).Y, 0.0);
        var uLocal3 = new Vector3d(match.U.X, match.U.Y, 0.0);
        var vLocal3 = new Vector3d(match.V.X, match.V.Y, 0.0);

        var midWorld = midLocal3.TransformBy(wallToWorld);
        var uWorld = uLocal3.TransformBy(wallToWorld).GetNormal();
        var vWorld = vLocal3.TransformBy(wallToWorld).GetNormal();
        double wallAngleRad = Math.Atan2(uWorld.Y, uWorld.X);
        double worldWallThk = (vLocal3 * match.Thickness).TransformBy(wallToWorld).Length;
        double worldOpenW = (uLocal3 * openingWidthMm).TransformBy(wallToWorld).Length;

        // 6. Place Opening ALWAYS as a clean BlockReference (either Library/Dynamic Block OR KTS Standard Block!)
        KtsBimStandards.EnsureLayer(db, tr, "A-DOOR");
        KtsBimStandards.EnsureLayer(db, tr, "A-DOOR-SWNG");
        KtsBimStandards.EnsureLayer(db, tr, "A-DOOR-IDEN");
        KtsBimStandards.EnsureLayer(db, tr, "A-GLAZ");
        KtsBimStandards.EnsureLayer(db, tr, "A-GLAZ-SILL");
        KtsBimStandards.EnsureLayer(db, tr, "A-GLAZ-IDEN");
        var arialId = KtsBimStandards.EnsureTextStyle(db, tr, "ARIAL", false);

        string placedLabel;
        if (!string.IsNullOrWhiteSpace(libraryDwgPath) && !string.IsNullOrWhiteSpace(libraryBlockName))
        {
            string doorLayer = fallbackLayer ?? ((openingKind == "window" || openingKind == "sliding_door") ? "A-GLAZ" : "A-DOOR");
            PlaceAlignedLibraryOrDynamicBlock(
                db, tr, modelSpace, libraryDwgPath, libraryBlockName, doorLayer,
                midWorld, wallAngleRad, worldOpenW, worldWallThk, swingLeft);
            placedLabel = $"Block '{libraryBlockName}'";
        }
        else
        {
            string stdBlkName = EnsureKtsStandardOpeningBlock(
                db, tr, openingKind, worldOpenW, worldWallThk, swingLeft, hingeAtStart);
            string doorLayer = (openingKind == "window" || openingKind == "sliding_door") ? "A-GLAZ" : "A-DOOR";
            var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
            var bref = new BlockReference(midWorld, bt[stdBlkName])
            {
                Layer = doorLayer,
                ColorIndex = 256,
                Rotation = wallAngleRad
            };
            modelSpace.AppendEntity(bref);
            tr.AddNewlyCreatedDBObject(bref, true);
            placedLabel = $"Block '{stdBlkName}'";
        }

        // 7. Optional Door/Window Mark Tag (placed cleanly on swing/exterior side)
        if (!string.IsNullOrWhiteSpace(mark))
        {
            double sideSign = swingLeft ? 1.0 : -1.0;
            var tagPos = midWorld + vWorld * (sideSign * (worldWallThk * 0.5 + (openingKind == "door" ? worldOpenW * 0.48 : 260.0)));
            var txt = new DBText();
            txt.SetDatabaseDefaults(db);
            txt.Height = 180.0;
            txt.TextString = mark.Trim();
            txt.Layer = (openingKind == "window" || openingKind == "sliding_door") ? "A-GLAZ-IDEN" : "A-DOOR-IDEN";
            txt.ColorIndex = 256;
            txt.TextStyleId = arialId;
            txt.Justify = AttachmentPoint.MiddleCenter;
            txt.AlignmentPoint = tagPos;
            modelSpace.AppendEntity(txt);
            tr.AddNewlyCreatedDBObject(txt, true);
            txt.AdjustAlignment(db);
        }

        if (isWallBlock && hostEnt is BlockReference brToRefresh)
            brToRefresh.RecordGraphicsModified(true);

        tr.Commit();
        ed.Regen();
        string hostNote = isWallBlock ? $"Block tường '{wallBlockName}'" : $"tường ({match.OverlapMax - match.OverlapMin:0}mm)";
        string hatchNote = oldHatchSpec is not null ? " + tự cắt Hatch" : string.Empty;
        return $"Đã cắt {hostNote}{hatchNote} & đặt {placedLabel} rộng {worldOpenW:0}mm{(string.IsNullOrWhiteSpace(mark) ? "" : $" [{mark}]")}.";
    }

    /// <summary>
    /// Places a Library or Dynamic Block aligned flush with the cut wall.
    /// If the block is a Dynamic Block exposing Width/Distance/Wall Thickness properties, updates them natively
    /// (preserving 100% of Dynamic Grips without distorting frames!). Otherwise scales cleanly to openingWidth.
    /// </summary>
    private static void PlaceAlignedLibraryOrDynamicBlock(
        Database db,
        Transaction tr,
        BlockTableRecord modelSpace,
        string dwgPath,
        string blockName,
        string targetLayer,
        Point3d midWorld,
        double wallAngleRad,
        double openingWidthMm,
        double wallThkMm,
        bool swingLeft)
    {
        ObjectId blkDefId = KtsCadActions.EnsureBlockDefinitionImportedPublic(db, tr, dwgPath, blockName);

        var bref = new BlockReference(midWorld, blkDefId)
        {
            Layer = targetLayer,
            ColorIndex = 256,
            Rotation = wallAngleRad
        };
        modelSpace.AppendEntity(bref);
        tr.AddNewlyCreatedDBObject(bref, true);
        KtsCadActions.AttachAttributesPublic(bref, blkDefId, tr);

        // 1. Try native Dynamic Block width / thickness parameters first (keeps Dynamic Grips 100% intact!)
        bool widthAdjustedByDyn = false;
        if (bref.IsDynamicBlock)
        {
            try
            {
                foreach (DynamicBlockReferenceProperty prop in bref.DynamicBlockReferencePropertyCollection)
                {
                    if (prop.ReadOnly) continue;
                    string pn = (prop.PropertyName ?? string.Empty).ToLowerInvariant();
                    if (!widthAdjustedByDyn &&
                        (pn.Contains("width") || pn.Contains("rong") || pn.Contains("rộng") ||
                         pn == "distance" || pn == "distance1" || pn == "d1" || pn.Contains("door")))
                    {
                        if (prop.Value is double)
                        {
                            prop.Value = openingWidthMm;
                            widthAdjustedByDyn = true;
                        }
                    }
                    else if (pn.Contains("wall") || pn.Contains("depth") || pn.Contains("thick") || pn.Contains("day") || pn.Contains("tuong"))
                    {
                        if (prop.Value is double)
                            prop.Value = wallThkMm;
                    }
                }
            }
            catch { /* continue gracefully if specific dynamic parameter rejects value */ }
        }

        // 2. If not adjusted via Dynamic property, scale cleanly to match openingWidthMm (only if needed)
        var (natW, natCenter) = MeasureBlockNativeSpan(db, tr, blkDefId);
        double scaleFactor = 1.0;
        if (!widthAdjustedByDyn && natW > 10.0)
        {
            // Keep 1:1 if already close (within 8%), otherwise fit neatly to opening width
            double ratio = openingWidthMm / natW;
            if (Math.Abs(ratio - 1.0) > 0.08 && ratio >= 0.25 && ratio <= 4.0)
            {
                scaleFactor = ratio;
                bref.ScaleFactors = new Scale3d(scaleFactor, swingLeft ? scaleFactor : -scaleFactor, scaleFactor);
            }
        }
        else if (!swingLeft && !bref.IsDynamicBlock)
        {
            bref.ScaleFactors = new Scale3d(1.0, -1.0, 1.0);
        }

        // 3. Re-center block onto the exact opening midpoint using its real GeometricExtents (handles off-center block origins!)
        try
        {
            var ext = bref.GeometricExtents;
            var curCenter = new Point3d(
                (ext.MinPoint.X + ext.MaxPoint.X) * 0.5,
                (ext.MinPoint.Y + ext.MaxPoint.Y) * 0.5,
                0.0);
            // Project correction strictly along wall direction U so swing arc depth does NOT pull door off wall centerline!
            var uDir = new Vector3d(Math.Cos(wallAngleRad), Math.Sin(wallAngleRad), 0.0);
            var delta = midWorld - curCenter;
            double deltaAlongU = delta.DotProduct(uDir);
            // Also align insertion origin Y to wall centerline if native origin was far off-center
            var vDir = new Vector3d(-uDir.Y, uDir.X, 0.0);
            double deltaAlongV = Math.Abs(natCenter.Y * scaleFactor) > wallThkMm * 0.9 ? 0.0 : delta.DotProduct(vDir);
            bref.TransformBy(Matrix3d.Displacement(uDir * deltaAlongU + vDir * deltaAlongV));
        }
        catch { /* keep midWorld origin if GeometricExtents unavailable */ }
    }

    private static (double Width, Point2d Center) MeasureBlockNativeSpan(Database db, Transaction tr, ObjectId blkDefId)
    {
        var btr = (BlockTableRecord)tr.GetObject(blkDefId, OpenMode.ForRead);
        double minX = double.PositiveInfinity, minY = double.PositiveInfinity;
        double maxX = double.NegativeInfinity, maxY = double.NegativeInfinity;
        foreach (ObjectId id in btr)
        {
            if (tr.GetObject(id, OpenMode.ForRead) is not Entity ent || !ent.Visible) continue;
            try
            {
                var ext = ent.GeometricExtents;
                if (ext.MinPoint.X < minX) minX = ext.MinPoint.X;
                if (ext.MaxPoint.X > maxX) maxX = ext.MaxPoint.X;
                if (ext.MinPoint.Y < minY) minY = ext.MinPoint.Y;
                if (ext.MaxPoint.Y > maxY) maxY = ext.MaxPoint.Y;
            }
            catch { /* skip entity without extents */ }
        }
        if (!double.IsFinite(minX) || !double.IsFinite(maxX))
            return (0.0, Point2d.Origin);
        return (maxX - minX, new Point2d((minX + maxX) * 0.5, (minY + maxY) * 0.5));
    }

    /// <summary>
    /// Creates (or reuses) a clean, non-exploded KTS standard Door / Sliding Door / Window Block
    /// centered at (0,0) along +X axis so moving/copying/mirroring the opening keeps all components together!
    /// </summary>
    private static string EnsureKtsStandardOpeningBlock(
        Database db,
        Transaction tr,
        string openingKind,
        double openingWidthMm,
        double wallThkMm,
        bool swingLeft,
        bool hingeAtStart)
    {
        string sideCode = swingLeft ? "L" : "R";
        string hingeCode = hingeAtStart ? "S" : "E";
        string prefix = openingKind switch
        {
            "sliding_door" => "KTS_SLIDE",
            "window" => "KTS_WIN",
            "cased_opening" => "KTS_OPEN",
            _ => "KTS_DOOR"
        };
        string blkName = $"{prefix}_{openingWidthMm:0}_T{wallThkMm:0}_{sideCode}{hingeCode}";

        var bt = (BlockTable)tr.GetObject(db.BlockTableId, OpenMode.ForRead);
        if (bt.Has(blkName)) return blkName;

        bt.UpgradeOpen();
        var btr = new BlockTableRecord { Name = blkName, Origin = Point3d.Origin };
        bt.Add(btr);
        tr.AddNewlyCreatedDBObject(btr, true);

        double halfW = openingWidthMm * 0.5;
        double halfT = wallThkMm * 0.5;
        double frameW = Math.Min(45.0, openingWidthMm * 0.1);
        double sideSign = swingLeft ? 1.0 : -1.0;

        void AddRect(double x0, double x1, double y0, double y1, string lay)
        {
            var pl = new Polyline(4);
            pl.AddVertexAt(0, new Point2d(x0, y0), 0, 0, 0);
            pl.AddVertexAt(1, new Point2d(x1, y0), 0, 0, 0);
            pl.AddVertexAt(2, new Point2d(x1, y1), 0, 0, 0);
            pl.AddVertexAt(3, new Point2d(x0, y1), 0, 0, 0);
            pl.Closed = true;
            pl.Layer = lay;
            pl.ColorIndex = 256;
            btr.AppendEntity(pl);
            tr.AddNewlyCreatedDBObject(pl, true);
        }
        void AddLine(double x0, double y0, double x1, double y1, string lay)
        {
            var ln = new Line(new Point3d(x0, y0, 0), new Point3d(x1, y1, 0)) { Layer = lay, ColorIndex = 256 };
            btr.AppendEntity(ln);
            tr.AddNewlyCreatedDBObject(ln, true);
        }

        if (openingKind == "door")
        {
            AddRect(-halfW, -halfW + frameW, -halfT, halfT, "A-DOOR");
            AddRect(halfW - frameW, halfW, -halfT, halfT, "A-DOOR");
            double clearW = Math.Max(200.0, openingWidthMm - 2.0 * frameW);
            double hingeX = hingeAtStart ? -halfW + frameW : halfW - frameW;
            double closedDir = hingeAtStart ? 1.0 : -1.0;
            double hingeY = sideSign * halfT;
            double lx0 = closedDir > 0 ? hingeX : hingeX - 40.0;
            double lx1 = closedDir > 0 ? hingeX + 40.0 : hingeX;
            double ly0 = sideSign > 0 ? hingeY : hingeY - clearW;
            double ly1 = sideSign > 0 ? hingeY + clearW : hingeY;
            AddRect(lx0, lx1, ly0, ly1, "A-DOOR");

            double Norm(double a) => ((a % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
            double aClosed = Norm(closedDir > 0 ? 0.0 : Math.PI);
            double aOpen = Norm(sideSign > 0 ? Math.PI * 0.5 : Math.PI * 1.5);
            double ccw = Norm(aOpen - aClosed);
            var arc = new Arc(new Point3d(hingeX, hingeY, 0), clearW, ccw <= Math.PI ? aClosed : aOpen, ccw <= Math.PI ? aOpen : aClosed)
            {
                Layer = "A-DOOR-SWNG",
                ColorIndex = 256
            };
            btr.AppendEntity(arc);
            tr.AddNewlyCreatedDBObject(arc, true);
        }
        else if (openingKind == "sliding_door")
        {
            AddRect(-halfW, -halfW + frameW, -halfT, halfT, "A-GLAZ");
            AddRect(halfW - frameW, halfW, -halfT, halfT, "A-GLAZ");
            double clearW = Math.Max(300.0, openingWidthMm - 2.0 * frameW);
            double leafW = clearW * 0.5 + 25.0;
            AddRect(-halfW + frameW, -halfW + frameW + leafW, 4.0, 34.0, "A-GLAZ");
            AddRect(halfW - frameW - leafW, halfW - frameW, -34.0, -4.0, "A-GLAZ");
            AddLine(-halfW, -halfT, halfW, -halfT, "A-GLAZ-SILL");
            AddLine(-halfW, halfT, halfW, halfT, "A-GLAZ-SILL");
        }
        else if (openingKind == "window")
        {
            AddRect(-halfW, -halfW + frameW, -halfT, halfT, "A-GLAZ");
            AddRect(halfW - frameW, halfW, -halfT, halfT, "A-GLAZ");
            AddLine(-halfW, -halfT, halfW, -halfT, "A-GLAZ-SILL");
            AddLine(-halfW, halfT, halfW, halfT, "A-GLAZ-SILL");
            AddLine(-halfW + frameW, -16.0, halfW - frameW, -16.0, "A-GLAZ");
            AddLine(-halfW + frameW, 16.0, halfW - frameW, 16.0, "A-GLAZ");
        }
        else
        {
            AddLine(-halfW, -halfT, halfW, -halfT, "A-DETL-THIN");
            AddLine(-halfW, halfT, halfW, halfT, "A-DETL-THIN");
        }

        return blkName;
    }

    public static void CreateWallHatch(BlockTableRecord owner, Transaction tr, IReadOnlyList<ObjectId> loopPolyIds, string patternName, double patternScale)
    {
        if (loopPolyIds.Count == 0) return;
        try
        {
            string pat = string.IsNullOrWhiteSpace(patternName) ? "ANSI31" : patternName.Trim().ToUpperInvariant();
            double sc = Math.Clamp(patternScale <= 0 ? 100.0 : patternScale, 0.5, 5000.0);

            var hatch = new Hatch();
            hatch.SetDatabaseDefaults(owner.Database);
            hatch.Layer = "A-WALL-PATT";
            hatch.ColorIndex = 256;
            if (!pat.Equals("SOLID", StringComparison.OrdinalIgnoreCase))
                hatch.PatternScale = sc;
            hatch.SetHatchPattern(HatchPatternType.PreDefined, pat);

            owner.AppendEntity(hatch);
            tr.AddNewlyCreatedDBObject(hatch, true);

            hatch.Associative = false;
            hatch.AppendLoop(HatchLoopTypes.External, new ObjectIdCollection { loopPolyIds[0] });
            for (int i = 1; i < loopPolyIds.Count; i++)
                hatch.AppendLoop(HatchLoopTypes.Default, new ObjectIdCollection { loopPolyIds[i] });

            // Re-apply PatternScale + SetHatchPattern AFTER AppendLoop so AutoCAD compiles the exact spacing!
            if (!pat.Equals("SOLID", StringComparison.OrdinalIgnoreCase))
            {
                hatch.PatternScale = sc;
                hatch.SetHatchPattern(HatchPatternType.PreDefined, pat);
            }
            hatch.EvaluateHatch(true);
        }
        catch { /* non-fatal: keep wall geometry even if hatch pattern fails */ }
    }

    private static HatchSpec? RemoveOverlappingWallHatches(BlockTableRecord owner, Transaction tr, List<Polyline> hostPolys)
    {
        double minX = double.PositiveInfinity, minY = double.PositiveInfinity;
        double maxX = double.NegativeInfinity, maxY = double.NegativeInfinity;
        foreach (var pl in hostPolys)
        {
            try
            {
                var e = pl.GeometricExtents;
                if (e.MinPoint.X < minX) minX = e.MinPoint.X;
                if (e.MinPoint.Y < minY) minY = e.MinPoint.Y;
                if (e.MaxPoint.X > maxX) maxX = e.MaxPoint.X;
                if (e.MaxPoint.Y > maxY) maxY = e.MaxPoint.Y;
            }
            catch { }
        }
        if (!double.IsFinite(minX)) return null;

        HatchSpec? found = null;
        foreach (ObjectId id in owner)
        {
            if (tr.GetObject(id, OpenMode.ForRead) is not Hatch h || h.IsErased) continue;
            if (!h.Layer.Equals("A-WALL-PATT", StringComparison.OrdinalIgnoreCase) &&
                !h.Layer.Equals("S-WALL-CONC-PATT", StringComparison.OrdinalIgnoreCase))
                continue;
            try
            {
                var he = h.GeometricExtents;
                bool overlaps = he.MaxPoint.X >= minX - 25 && he.MinPoint.X <= maxX + 25 &&
                                he.MaxPoint.Y >= minY - 25 && he.MinPoint.Y <= maxY + 25;
                if (!overlaps) continue;
                found ??= new HatchSpec(h.PatternName, h.PatternScale > 0 ? h.PatternScale : 100.0);
                h.UpgradeOpen();
                h.Erase();
            }
            catch { }
        }
        return found;
    }

    private static List<Polyline> CollectWallPolylines(BlockTableRecord btr, Transaction tr)
    {
        var res = new List<Polyline>();
        foreach (ObjectId id in btr)
        {
            if (tr.GetObject(id, OpenMode.ForRead) is Polyline pl && !pl.IsErased && pl.Closed && pl.NumberOfVertices >= 4)
                res.Add(pl);
        }
        return res;
    }

    private static Polyline? FindConcentricPartnerRing(BlockTableRecord space, Transaction tr, Polyline picked)
    {
        Extents3d pExt;
        try { pExt = picked.GeometricExtents; } catch { return null; }

        foreach (ObjectId id in space)
        {
            if (id == picked.ObjectId) continue;
            if (tr.GetObject(id, OpenMode.ForRead) is not Polyline other || other.IsErased || !other.Closed || other.NumberOfVertices < 4)
                continue;
            if (!other.Layer.Equals(picked.Layer, StringComparison.OrdinalIgnoreCase)) continue;
            try
            {
                var oExt = other.GeometricExtents;
                bool pContainsO = pExt.MinPoint.X <= oExt.MinPoint.X + 5 && pExt.MaxPoint.X >= oExt.MaxPoint.X - 5 &&
                                  pExt.MinPoint.Y <= oExt.MinPoint.Y + 5 && pExt.MaxPoint.Y >= oExt.MaxPoint.Y - 5;
                bool oContainsP = oExt.MinPoint.X <= pExt.MinPoint.X + 5 && oExt.MaxPoint.X >= pExt.MaxPoint.X - 5 &&
                                  oExt.MinPoint.Y <= pExt.MinPoint.Y + 5 && oExt.MaxPoint.Y >= pExt.MaxPoint.Y - 5;
                if (!pContainsO && !oContainsP) continue;
                double dMin = Math.Abs(pExt.MinPoint.X - oExt.MinPoint.X);
                double dMax = Math.Abs(pExt.MaxPoint.X - oExt.MaxPoint.X);
                if ((dMin >= 45 && dMin <= 750) || (dMax >= 45 && dMax <= 750))
                    return other;
            }
            catch { }
        }
        return null;
    }

    private static WallLegMatch? FindBestWallLegInPolys(
        List<Polyline> polys,
        Point2d clickPt,
        double openingWidthMm,
        out Polyline? polyA,
        out Polyline? polyB)
    {
        polyA = null;
        polyB = null;
        WallLegMatch? best = null;

        // 1. Check single-polyline wall legs
        foreach (var pl in polys)
        {
            var m = FindSinglePolyWallLeg(ExtractCleanVerts(pl), clickPt, openingWidthMm);
            if (m is not null && (best is null || m.DistScore < best.DistScore))
            {
                best = m;
                polyA = pl;
                polyB = null;
            }
        }

        // 2. Check concentric 2-ring pairs (outer + inner closed room loops)
        for (int i = 0; i < polys.Count; i++)
        {
            for (int j = i + 1; j < polys.Count; j++)
            {
                var vA = ExtractCleanVerts(polys[i]);
                var vB = ExtractCleanVerts(polys[j]);
                var m = FindTwoRingWallLeg(vA, vB, clickPt, openingWidthMm);
                if (m is not null && (best is null || m.DistScore < best.DistScore))
                {
                    best = m;
                    polyA = polys[i];
                    polyB = polys[j];
                }
            }
        }

        return best;
    }

    private static WallLegMatch? FindSinglePolyWallLeg(List<Point2d> verts, Point2d clickPt, double openingWidthMm)
    {
        int nv = verts.Count;
        if (nv < 4) return null;
        WallLegMatch? best = null;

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

                if (uA.DotProduct(uB) > -0.985) continue;
                var cand = EvaluateEdgePair(false, false, i, j, a0, lenA, uA, nA, b0, b1, clickPt, openingWidthMm);
                if (cand is not null && (best is null || cand.DistScore < best.DistScore))
                    best = cand;
            }
        }
        return best;
    }

    private static WallLegMatch? FindTwoRingWallLeg(List<Point2d> vertsA, List<Point2d> vertsB, Point2d clickPt, double openingWidthMm)
    {
        int countA = vertsA.Count, countB = vertsB.Count;
        if (countA < 3 || countB < 3) return null;
        WallLegMatch? best = null;

        // Ensure vertsB winds opposite to vertsA so EdgeA and EdgeB are antiparallel
        for (int i = 0; i < countA; i++)
        {
            var a0 = vertsA[i];
            var a1 = vertsA[(i + 1) % countA];
            double lenA = a0.GetDistanceTo(a1);
            if (lenA < openingWidthMm * 0.5) continue;
            var uA = (a1 - a0).GetNormal();
            var normA = new Vector2d(-uA.Y, uA.X);

            for (int j = 0; j < countB; j++)
            {
                var b0 = vertsB[j];
                var b1 = vertsB[(j + 1) % countB];
                double lenB = b0.GetDistanceTo(b1);
                if (lenB < openingWidthMm * 0.5) continue;
                var uB = (b1 - b0).GetNormal();

                if (Math.Abs(uA.DotProduct(uB)) < 0.985) continue;
                if (uA.DotProduct(uB) > 0.985)
                {
                    // Reverse vertsB so B walks opposite to A for clean C-shape merge, and flag ReversePolyB = true!
                    vertsB.Reverse();
                    return FindTwoRingWallLegAntiparallel(vertsA, vertsB, clickPt, openingWidthMm, reversePolyB: true);
                }

                var cand = EvaluateEdgePair(true, false, i, j, a0, lenA, uA, normA, b0, b1, clickPt, openingWidthMm);
                if (cand is not null && (best is null || cand.DistScore < best.DistScore))
                    best = cand;
            }
        }
        return best;
    }

    private static WallLegMatch? FindTwoRingWallLegAntiparallel(
        List<Point2d> vertsA, List<Point2d> vertsB, Point2d clickPt, double openingWidthMm, bool reversePolyB)
    {
        int countA = vertsA.Count, countB = vertsB.Count;
        WallLegMatch? best = null;
        for (int i = 0; i < countA; i++)
        {
            var a0 = vertsA[i];
            var a1 = vertsA[(i + 1) % countA];
            double lenA = a0.GetDistanceTo(a1);
            if (lenA < openingWidthMm * 0.5) continue;
            var uA = (a1 - a0).GetNormal();
            var normA = new Vector2d(-uA.Y, uA.X);

            for (int j = 0; j < countB; j++)
            {
                var b0 = vertsB[j];
                var b1 = vertsB[(j + 1) % countB];
                double lenB = b0.GetDistanceTo(b1);
                if (lenB < openingWidthMm * 0.5) continue;
                var uB = (b1 - b0).GetNormal();
                if (uA.DotProduct(uB) > -0.985) continue;

                var cand = EvaluateEdgePair(true, reversePolyB, i, j, a0, lenA, uA, normA, b0, b1, clickPt, openingWidthMm);
                if (cand is not null && (best is null || cand.DistScore < best.DistScore))
                    best = cand;
            }
        }
        return best;
    }

    private static WallLegMatch? EvaluateEdgePair(
        bool isTwoRing,
        bool reversePolyB,
        int i, int j,
        Point2d a0, double lenA, Vector2d uA, Vector2d nA,
        Point2d b0, Point2d b1,
        Point2d clickPt, double openingWidthMm)
    {
        double signedSep = (b0 - a0).DotProduct(nA);
        double thk = Math.Abs(signedSep);
        if (thk < 45.0 || thk > 750.0) return null;

        var vIn = signedSep >= 0 ? nA : -nA;
        double sB0 = (b0 - a0).DotProduct(uA);
        double sB1 = (b1 - a0).DotProduct(uA);
        double ovMin = Math.Max(0.0, Math.Min(sB0, sB1));
        double ovMax = Math.Min(lenA, Math.Max(sB0, sB1));
        if (ovMax - ovMin < openingWidthMm) return null;

        double sClick = (clickPt - a0).DotProduct(uA);
        if (sClick < ovMin - 180.0 || sClick > ovMax + 180.0) return null;

        double tClick = (clickPt - a0).DotProduct(vIn);
        double distToCenter = Math.Abs(tClick - thk * 0.5);
        if (distToCenter > thk * 0.85 + 250.0) return null;

        return new WallLegMatch(isTwoRing, reversePolyB, i, j, uA, vIn, a0 + vIn * (thk * 0.5), thk, ovMin, ovMax, distToCenter);
    }

    private static List<Point2d> ExtractCleanVerts(Polyline pl)
    {
        var verts = new List<Point2d>(pl.NumberOfVertices);
        for (int i = 0; i < pl.NumberOfVertices; i++)
        {
            var pt = pl.GetPoint2dAt(i);
            if (verts.Count == 0 || pt.GetDistanceTo(verts[^1]) > 1e-3) verts.Add(pt);
        }
        if (verts.Count >= 2 && verts[0].GetDistanceTo(verts[^1]) < 1e-3) verts.RemoveAt(verts.Count - 1);
        return verts;
    }

    private static ObjectId AddCleanClosedPoly(BlockTableRecord owner, Transaction tr, List<Point2d> polyPts, string layer)
    {
        var cleaned = new List<Point2d>(polyPts.Count);
        foreach (var p in polyPts)
        {
            if (cleaned.Count == 0 || p.GetDistanceTo(cleaned[^1]) > 1.0)
                cleaned.Add(p);
        }
        if (cleaned.Count >= 2 && cleaned[0].GetDistanceTo(cleaned[^1]) <= 1.0)
            cleaned.RemoveAt(cleaned.Count - 1);
        if (cleaned.Count < 3) return ObjectId.Null;

        var pl = new Polyline(cleaned.Count);
        for (int k = 0; k < cleaned.Count; k++) pl.AddVertexAt(k, cleaned[k], 0, 0, 0);
        pl.Closed = true;
        pl.Layer = layer;
        pl.ColorIndex = 256;
        owner.AppendEntity(pl);
        tr.AddNewlyCreatedDBObject(pl, true);
        return pl.ObjectId;
    }

    private static bool IsWallLayer(string? layer) =>
        !string.IsNullOrWhiteSpace(layer) &&
        (layer.StartsWith("A-WALL", StringComparison.OrdinalIgnoreCase) ||
         layer.StartsWith("S-WALL", StringComparison.OrdinalIgnoreCase) ||
         layer.Contains("TUONG", StringComparison.OrdinalIgnoreCase));
}
