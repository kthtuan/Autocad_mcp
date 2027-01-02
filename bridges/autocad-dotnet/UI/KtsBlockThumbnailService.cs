using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.Geometry;
using MediaBrush = System.Windows.Media.Brush;
using MediaColor = System.Windows.Media.Color;
using MediaPen = System.Windows.Media.Pen;
using MediaPoint = System.Windows.Point;

namespace KtsData.AutoCadMcp.Bridge.UI;

/// <summary>
/// Renders crisp 2D CAD wireframe thumbnails directly from external library DWG files via read-only
/// AutoCAD side-Database (FileShare.ReadWrite — zero file locks) and caches PNGs on local disk under
/// %LOCALAPPDATA%\KTS-Data\AutoCAD-MCP\thumb-cache\v1\ for instant reloads.
/// MUST be invoked on AutoCAD's main thread (uses Database.ReadDwgFile).
/// </summary>
public static class KtsBlockThumbnailService
{
    private const int ThumbDipW = 148;
    private const int ThumbDipH = 74;
    private const int PixelW = ThumbDipW * 2;
    private const int PixelH = ThumbDipH * 2;

    private static readonly Dictionary<string, BitmapSource> MemoryCache = new(StringComparer.OrdinalIgnoreCase);
    private static readonly SolidColorBrush CanvasBg = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x0E, 0x12, 0x18)));
    private static readonly SolidColorBrush SubtleGrid = Freeze(new SolidColorBrush(MediaColor.FromArgb(24, 148, 163, 184)));

    private static string CacheDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "KTS-Data", "AutoCAD-MCP", "thumb-cache", "v1");

    private sealed record Segment2D(double X1, double Y1, double X2, double Y2, short Aci);
    private sealed record Circle2D(double Cx, double Cy, double R, short Aci);

    public static BitmapSource? TryGetCachedThumbnail(string dwgPath, string blockName)
    {
        string key = BuildCacheKey(dwgPath, blockName);
        if (MemoryCache.TryGetValue(key, out var mem)) return mem;

        string pngPath = Path.Combine(CacheDir, key + ".png");
        if (!File.Exists(pngPath)) return null;

        try
        {
            var bmp = LoadPngFrozen(pngPath);
            MemoryCache[key] = bmp;
            return bmp;
        }
        catch
        {
            return null;
        }
    }

    /// <summary>
    /// Renders thumbnails for a batch of blocks sharing the same library DWG by opening the DWG ONCE.
    /// Returns number of thumbnails freshly generated.
    /// </summary>
    public static int RenderBatchForDwg(string dwgPath, IReadOnlyList<BlockListViewItem> items)
    {
        if (items.Count == 0 || !File.Exists(dwgPath)) return 0;

        // First satisfy any already cached items without opening the DWG
        var missing = new List<BlockListViewItem>();
        foreach (var item in items)
        {
            var cached = TryGetCachedThumbnail(dwgPath, item.Name);
            if (cached is not null)
                item.Thumbnail = cached;
            else
                missing.Add(item);
        }
        if (missing.Count == 0) return 0;

        Directory.CreateDirectory(CacheDir);
        int rendered = 0;

        try
        {
            using var sideDb = new Database(false, true);
            sideDb.ReadDwgFile(dwgPath, FileOpenMode.OpenForReadAndAllShare, true, string.Empty);

            using var tr = sideDb.TransactionManager.StartTransaction();
            var bt = (BlockTable)tr.GetObject(sideDb.BlockTableId, OpenMode.ForRead);
            var layerColors = ReadLayerColors(sideDb, tr);

            foreach (var item in missing)
            {
                if (!bt.Has(item.Name)) continue;
                try
                {
                    var btr = (BlockTableRecord)tr.GetObject(bt[item.Name], OpenMode.ForRead);
                    var segs = new List<Segment2D>(128);
                    var circles = new List<Circle2D>(32);
                    short fallbackAci = DefaultAciForLayer(item.DefaultLayer);

                    CollectBlockPrimitives(btr, tr, Matrix3d.Identity, layerColors, fallbackAci, segs, circles, depth: 0);

                    var bmp = RenderPrimitivesBitmap(segs, circles, fallbackAci);
                    string key = BuildCacheKey(dwgPath, item.Name);
                    MemoryCache[key] = bmp;
                    SavePngQuiet(bmp, Path.Combine(CacheDir, key + ".png"));
                    item.Thumbnail = bmp;
                    rendered++;
                }
                catch
                {
                    // Skip broken individual block safely without blocking the rest of the batch
                }
            }
            tr.Commit();
        }
        catch
        {
            // Ignore unreadable external DWG safely
        }

        return rendered;
    }

    private static Dictionary<string, short> ReadLayerColors(Database db, Transaction tr)
    {
        var map = new Dictionary<string, short>(StringComparer.OrdinalIgnoreCase);
        var lt = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);
        foreach (ObjectId id in lt)
        {
            if (tr.GetObject(id, OpenMode.ForRead) is LayerTableRecord rec)
                map[rec.Name] = rec.Color.ColorIndex;
        }
        return map;
    }

    private static void CollectBlockPrimitives(
        BlockTableRecord btr,
        Transaction tr,
        Matrix3d xform,
        Dictionary<string, short> layerColors,
        short fallbackAci,
        List<Segment2D> segs,
        List<Circle2D> circles,
        int depth)
    {
        if (depth > 2 || segs.Count > 650) return;

        foreach (ObjectId entId in btr)
        {
            if (segs.Count > 650) break;
            if (tr.GetObject(entId, OpenMode.ForRead) is not Entity ent) continue;
            if (!ent.Visible) continue;

            short aci = ResolveAci(ent, layerColors, fallbackAci);

            switch (ent)
            {
                case Line ln:
                {
                    var p1 = ln.StartPoint.TransformBy(xform);
                    var p2 = ln.EndPoint.TransformBy(xform);
                    segs.Add(new Segment2D(p1.X, p1.Y, p2.X, p2.Y, aci));
                    break;
                }
                case Polyline pl:
                {
                    int n = pl.NumberOfVertices;
                    if (n < 2) break;
                    int segCount = pl.Closed ? n : n - 1;
                    for (int i = 0; i < segCount && segs.Count < 650; i++)
                    {
                        var st = pl.GetSegmentType(i);
                        if (st == SegmentType.Arc)
                        {
                            var arc = pl.GetArcSegment2dAt(i);
                            SampleArc2d(arc.Center, arc.Radius, arc.StartAngle, arc.EndAngle, arc.IsClockWise, xform, aci, segs);
                        }
                        else if (st == SegmentType.Line)
                        {
                            var ls = pl.GetLineSegmentAt(i);
                            var p1 = new Point3d(ls.StartPoint.X, ls.StartPoint.Y, 0).TransformBy(xform);
                            var p2 = new Point3d(ls.EndPoint.X, ls.EndPoint.Y, 0).TransformBy(xform);
                            segs.Add(new Segment2D(p1.X, p1.Y, p2.X, p2.Y, aci));
                        }
                    }
                    break;
                }
                case Polyline2d p2d:
                {
                    var pts = new List<Point3d>();
                    foreach (ObjectId vId in p2d)
                    {
                        if (tr.GetObject(vId, OpenMode.ForRead) is Vertex2d v2)
                            pts.Add(v2.Position.TransformBy(xform));
                    }
                    for (int i = 0; i + 1 < pts.Count && segs.Count < 650; i++)
                        segs.Add(new Segment2D(pts[i].X, pts[i].Y, pts[i + 1].X, pts[i + 1].Y, aci));
                    if (p2d.Closed && pts.Count >= 3)
                        segs.Add(new Segment2D(pts[^1].X, pts[^1].Y, pts[0].X, pts[0].Y, aci));
                    break;
                }
                case Circle cir:
                {
                    var c = cir.Center.TransformBy(xform);
                    var edge = (cir.Center + new Vector3d(cir.Radius, 0, 0)).TransformBy(xform);
                    double r = c.DistanceTo(edge);
                    if (r > 1e-6) circles.Add(new Circle2D(c.X, c.Y, r, aci));
                    break;
                }
                case Arc arc:
                {
                    SampleAcadArc(arc, xform, aci, segs);
                    break;
                }
                case Ellipse el:
                {
                    SampleCurve(el, xform, aci, segs, 18);
                    break;
                }
                case Spline sp:
                {
                    SampleCurve(sp, xform, aci, segs, 16);
                    break;
                }
                case Solid sol:
                {
                    var p0 = sol.GetPointAt(0).TransformBy(xform);
                    var p1 = sol.GetPointAt(1).TransformBy(xform);
                    var p2 = sol.GetPointAt(2).TransformBy(xform);
                    var p3 = sol.GetPointAt(3).TransformBy(xform);
                    segs.Add(new Segment2D(p0.X, p0.Y, p1.X, p1.Y, aci));
                    segs.Add(new Segment2D(p1.X, p1.Y, p3.X, p3.Y, aci));
                    segs.Add(new Segment2D(p3.X, p3.Y, p2.X, p2.Y, aci));
                    segs.Add(new Segment2D(p2.X, p2.Y, p0.X, p0.Y, aci));
                    break;
                }
                case BlockReference br:
                {
                    if (depth < 2 && br.BlockTableRecord.IsValid)
                    {
                        if (tr.GetObject(br.BlockTableRecord, OpenMode.ForRead) is BlockTableRecord childBtr && !childBtr.IsLayout)
                            CollectBlockPrimitives(childBtr, tr, xform * br.BlockTransform, layerColors, aci, segs, circles, depth + 1);
                    }
                    break;
                }
            }
        }
    }

    private static void SampleArc2d(
        Point2d center, double radius, double startAng, double endAng, bool cw,
        Matrix3d xform, short aci, List<Segment2D> segs)
    {
        if (radius <= 1e-6) return;
        double sweep = cw ? (startAng - endAng) : (endAng - startAng);
        while (sweep <= 0) sweep += Math.PI * 2.0;
        if (sweep > Math.PI * 2.0) sweep = Math.PI * 2.0;
        int steps = Math.Clamp((int)Math.Ceiling(sweep / (Math.PI / 8.0)), 4, 24);
        Point3d prev = new Point3d(center.X + radius * Math.Cos(startAng), center.Y + radius * Math.Sin(startAng), 0).TransformBy(xform);
        for (int i = 1; i <= steps; i++)
        {
            double ang = cw ? startAng - sweep * i / steps : startAng + sweep * i / steps;
            var cur = new Point3d(center.X + radius * Math.Cos(ang), center.Y + radius * Math.Sin(ang), 0).TransformBy(xform);
            segs.Add(new Segment2D(prev.X, prev.Y, cur.X, cur.Y, aci));
            prev = cur;
        }
    }

    private static void SampleAcadArc(Arc arc, Matrix3d xform, short aci, List<Segment2D> segs)
    {
        SampleCurve(arc, xform, aci, segs, 14);
    }

    private static void SampleCurve(Curve curve, Matrix3d xform, short aci, List<Segment2D> segs, int steps)
    {
        try
        {
            double p0 = curve.StartParam;
            double p1 = curve.EndParam;
            if (Math.Abs(p1 - p0) < 1e-9) return;
            Point3d prev = curve.GetPointAtParameter(p0).TransformBy(xform);
            for (int i = 1; i <= steps; i++)
            {
                double t = p0 + (p1 - p0) * i / steps;
                var cur = curve.GetPointAtParameter(t).TransformBy(xform);
                segs.Add(new Segment2D(prev.X, prev.Y, cur.X, cur.Y, aci));
                prev = cur;
            }
        }
        catch { /* ignore degenerate curves */ }
    }

    private static BitmapSource RenderPrimitivesBitmap(List<Segment2D> segs, List<Circle2D> circles, short fallbackAci)
    {
        double minX = double.PositiveInfinity, minY = double.PositiveInfinity;
        double maxX = double.NegativeInfinity, maxY = double.NegativeInfinity;

        void Expand(double x, double y)
        {
            if (double.IsNaN(x) || double.IsInfinity(x) || double.IsNaN(y) || double.IsInfinity(y)) return;
            if (x < minX) minX = x;
            if (x > maxX) maxX = x;
            if (y < minY) minY = y;
            if (y > maxY) maxY = y;
        }

        foreach (var s in segs) { Expand(s.X1, s.Y1); Expand(s.X2, s.Y2); }
        foreach (var c in circles) { Expand(c.Cx - c.R, c.Cy - c.R); Expand(c.Cx + c.R, c.Cy + c.R); }

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.DrawRectangle(CanvasBg, null, new Rect(0, 0, ThumbDipW, ThumbDipH));
            // Subtle CAD crosshair background accent
            var gridPen = new MediaPen(SubtleGrid, 0.5);
            dc.DrawLine(gridPen, new MediaPoint(0, ThumbDipH * 0.5), new MediaPoint(ThumbDipW, ThumbDipH * 0.5));
            dc.DrawLine(gridPen, new MediaPoint(ThumbDipW * 0.5, 0), new MediaPoint(ThumbDipW * 0.5, ThumbDipH));

            if (double.IsFinite(minX) && double.IsFinite(maxX) && double.IsFinite(minY) && double.IsFinite(maxY))
            {
                double w = Math.Max(maxX - minX, 1e-3);
                double h = Math.Max(maxY - minY, 1e-3);
                const double pad = 9.0;
                double availW = ThumbDipW - 2 * pad;
                double availH = ThumbDipH - 2 * pad;
                double scale = Math.Min(availW / w, availH / h);
                double cx = (minX + maxX) * 0.5;
                double cy = (minY + maxY) * 0.5;

                MediaPoint Map(double wx, double wy) => new(
                    ThumbDipW * 0.5 + (wx - cx) * scale,
                    ThumbDipH * 0.5 - (wy - cy) * scale);

                var penCache = new Dictionary<short, MediaPen>();
                MediaPen PenFor(short aci)
                {
                    if (penCache.TryGetValue(aci, out var existing)) return existing;
                    string hex = KtsBimStandards.AciToHex(aci);
                    var color = (MediaColor)(System.Windows.Media.ColorConverter.ConvertFromString(hex) ?? MediaColor.FromRgb(0x67, 0xE8, 0xF9));
                    // Lift very dark grays so they stay crisp on #0E1218 canvas
                    if (color.R < 95 && color.G < 95 && color.B < 95)
                        color = MediaColor.FromRgb(0x94, 0xA3, 0xB8);
                    var brush = new SolidColorBrush(color);
                    brush.Freeze();
                    var p = new MediaPen(brush, 1.15) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
                    p.Freeze();
                    penCache[aci] = p;
                    return p;
                }

                foreach (var s in segs)
                    dc.DrawLine(PenFor(s.Aci), Map(s.X1, s.Y1), Map(s.X2, s.Y2));

                foreach (var c in circles)
                {
                    double rPx = Math.Max(c.R * scale, 1.0);
                    dc.DrawEllipse(null, PenFor(c.Aci), Map(c.Cx, c.Cy), rPx, rPx);
                }
            }
            else
            {
                // Empty/text-only block fallback motif
                var p = new MediaPen(new SolidColorBrush(MediaColor.FromRgb(0x38, 0xBD, 0xF8)), 1.2);
                dc.DrawRectangle(null, p, new Rect(ThumbDipW * 0.5 - 16, ThumbDipH * 0.5 - 12, 32, 24));
                dc.DrawLine(p, new MediaPoint(ThumbDipW * 0.5 - 16, ThumbDipH * 0.5 - 12), new MediaPoint(ThumbDipW * 0.5 + 16, ThumbDipH * 0.5 + 12));
            }
        }

        var rtb = new RenderTargetBitmap(PixelW, PixelH, 192.0, 192.0, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    /// <summary>
    /// Renders a live crisp CAD preview of the KTS standard opening (swing door, sliding door,
    /// window, or cased opening) reflecting the exact swing direction, hinge side, width, and mark.
    /// </summary>
    public static BitmapSource RenderStandardOpeningPreview(
        string openingKind,
        bool swingLeft,
        bool hingeAtStart,
        double widthMm,
        string mark)
    {
        const int w = 136, h = 112;
        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.DrawRectangle(CanvasBg, null, new Rect(0, 0, w, h));
            var gridPen = new MediaPen(SubtleGrid, 0.5);
            dc.DrawLine(gridPen, new MediaPoint(0, h * 0.5), new MediaPoint(w, h * 0.5));

            var wallFill = Freeze(new SolidColorBrush(MediaColor.FromArgb(95, 250, 204, 21)));
            var wallPen  = new MediaPen(Freeze(new SolidColorBrush(MediaColor.FromRgb(250, 204, 21))), 1.4);
            var doorPen  = new MediaPen(Freeze(new SolidColorBrush(MediaColor.FromRgb(232, 163, 61))), 1.6);
            var swingPen = new MediaPen(Freeze(new SolidColorBrush(MediaColor.FromRgb(148, 163, 184))), 1.1)
            {
                DashStyle = DashStyles.Dash
            };
            var glazPen  = new MediaPen(Freeze(new SolidColorBrush(MediaColor.FromRgb(56, 189, 248))), 1.5);
            var sillPen  = new MediaPen(Freeze(new SolidColorBrush(MediaColor.FromRgb(148, 163, 184))), 1.0);

            double wallY = openingKind == "door" ? (swingLeft ? 74 : 38) : h * 0.5;
            double halfT = 7.5;
            double openX0 = 32, openX1 = w - 32;
            double openW = openX1 - openX0;

            // Left & right cut wall piers
            dc.DrawRectangle(wallFill, wallPen, new Rect(6, wallY - halfT, openX0 - 6, halfT * 2));
            dc.DrawRectangle(wallFill, wallPen, new Rect(openX1, wallY - halfT, w - 6 - openX1, halfT * 2));

            if (openingKind == "door")
            {
                // Jambs
                dc.DrawRectangle(null, doorPen, new Rect(openX0, wallY - halfT, 5, halfT * 2));
                dc.DrawRectangle(null, doorPen, new Rect(openX1 - 5, wallY - halfT, 5, halfT * 2));
                double clearW = openW - 10;
                double hingeX = hingeAtStart ? openX0 + 5 : openX1 - 5;
                double dirY = swingLeft ? -1.0 : 1.0; // WPF Y points downward; "left" = upward on plan!
                double hingeY = wallY + dirY * halfT;
                double tipY = hingeY + dirY * Math.Min(clearW, 46);
                double arcR = Math.Abs(tipY - hingeY);
                double closedX = hingeAtStart ? hingeX + arcR : hingeX - arcR;

                // Open door leaf
                double leafX = hingeAtStart ? hingeX : hingeX - 3.5;
                dc.DrawRectangle(Freeze(new SolidColorBrush(MediaColor.FromRgb(232, 163, 61))), null,
                    new Rect(leafX, Math.Min(hingeY, tipY), 3.5, arcR));

                // 90-degree swing arc
                var arcGeo = new StreamGeometry();
                using (var ctx = arcGeo.Open())
                {
                    ctx.BeginFigure(new MediaPoint(hingeX, tipY), false, false);
                    bool cw = (hingeAtStart && swingLeft) || (!hingeAtStart && !swingLeft);
                    ctx.ArcTo(new MediaPoint(closedX, hingeY), new System.Windows.Size(arcR, arcR), 0, false,
                        cw ? SweepDirection.Clockwise : SweepDirection.Counterclockwise, true, true);
                }
                arcGeo.Freeze();
                dc.DrawGeometry(null, swingPen, arcGeo);
            }
            else if (openingKind == "sliding_door")
            {
                dc.DrawRectangle(null, glazPen, new Rect(openX0, wallY - halfT, 4, halfT * 2));
                dc.DrawRectangle(null, glazPen, new Rect(openX1 - 4, wallY - halfT, 4, halfT * 2));
                dc.DrawLine(sillPen, new MediaPoint(openX0, wallY - halfT), new MediaPoint(openX1, wallY - halfT));
                dc.DrawLine(sillPen, new MediaPoint(openX0, wallY + halfT), new MediaPoint(openX1, wallY + halfT));
                double mid = (openX0 + openX1) * 0.5;
                dc.DrawRectangle(null, glazPen, new Rect(openX0 + 4, wallY - 4.5, mid - openX0, 3.2));
                dc.DrawRectangle(null, glazPen, new Rect(mid - 4, wallY + 1.3, openX1 - mid, 3.2));
            }
            else if (openingKind == "window")
            {
                dc.DrawRectangle(null, glazPen, new Rect(openX0, wallY - halfT, 4, halfT * 2));
                dc.DrawRectangle(null, glazPen, new Rect(openX1 - 4, wallY - halfT, 4, halfT * 2));
                dc.DrawLine(sillPen, new MediaPoint(openX0, wallY - halfT), new MediaPoint(openX1, wallY - halfT));
                dc.DrawLine(sillPen, new MediaPoint(openX0, wallY + halfT), new MediaPoint(openX1, wallY + halfT));
                dc.DrawLine(glazPen, new MediaPoint(openX0 + 4, wallY - 2), new MediaPoint(openX1 - 4, wallY - 2));
                dc.DrawLine(glazPen, new MediaPoint(openX0 + 4, wallY + 2), new MediaPoint(openX1 - 4, wallY + 2));
            }
            else
            {
                dc.DrawLine(sillPen, new MediaPoint(openX0, wallY - halfT), new MediaPoint(openX1, wallY - halfT));
                dc.DrawLine(sillPen, new MediaPoint(openX0, wallY + halfT), new MediaPoint(openX1, wallY + halfT));
            }

            // Bottom width + mark label
            string caption = string.IsNullOrWhiteSpace(mark) ? $"{widthMm:0} mm" : $"{mark.Trim()} · {widthMm:0} mm";
            var ft = new FormattedText(caption, System.Globalization.CultureInfo.InvariantCulture,
                System.Windows.FlowDirection.LeftToRight, new Typeface("Consolas"), 9.5,
                Freeze(new SolidColorBrush(MediaColor.FromRgb(147, 197, 253))), 1.0);
            dc.DrawText(ft, new MediaPoint((w - ft.Width) * 0.5, h - 15));
        }

        var rtb = new RenderTargetBitmap(w * 2, h * 2, 192.0, 192.0, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    private static short ResolveAci(Entity ent, Dictionary<string, short> layerColors, short fallbackAci)
    {
        int c = ent.ColorIndex;
        if (c > 0 && c < 256) return (short)c;
        if (!string.IsNullOrEmpty(ent.Layer) && layerColors.TryGetValue(ent.Layer, out short lc) && lc > 0 && lc < 256)
            return lc;
        return fallbackAci;
    }

    private static short DefaultAciForLayer(string layerName)
    {
        var spec = KtsBimStandards.Layers.FirstOrDefault(l => l.Name.Equals(layerName, StringComparison.OrdinalIgnoreCase));
        return spec?.ColorIndex ?? 140;
    }

    private static string BuildCacheKey(string dwgPath, string blockName)
    {
        long ticks = File.Exists(dwgPath) ? File.GetLastWriteTimeUtc(dwgPath).Ticks : 0;
        string raw = $"{Path.GetFileName(dwgPath)}|{ticks}|{blockName}";
        byte[] hash = SHA256.HashData(Encoding.UTF8.GetBytes(raw));
        return Convert.ToHexString(hash)[..20];
    }

    private static BitmapSource LoadPngFrozen(string path)
    {
        var bmp = new BitmapImage();
        bmp.BeginInit();
        bmp.CacheOption = BitmapCacheOption.OnLoad;
        bmp.UriSource = new Uri(path, UriKind.Absolute);
        bmp.EndInit();
        bmp.Freeze();
        return bmp;
    }

    private static void SavePngQuiet(BitmapSource bmp, string path)
    {
        try
        {
            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(bmp));
            using var fs = File.Create(path);
            enc.Save(fs);
        }
        catch { /* non-fatal cache write error */ }
    }

    private static T Freeze<T>(T f) where T : Freezable { f.Freeze(); return f; }
}
