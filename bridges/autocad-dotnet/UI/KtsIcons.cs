using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using MediaBrush = System.Windows.Media.Brush;
using MediaColor = System.Windows.Media.Color;
using MediaPen = System.Windows.Media.Pen;
using MediaPoint = System.Windows.Point;
using MediaSize = System.Windows.Size;

namespace KtsData.AutoCadMcp.Bridge.UI;

public enum KtsIconKind
{
    Studio,
    Layers,
    Draft,
    Library,
    Audit,
    Mcp,
    Undo,
    Collapse,
    Expand
}

/// <summary>
/// Shared KTS BIM Suite icon renderer synchronized 1:1 with the MCP_Sketchup icon family:
/// - Signature chamfered octagon badge (#243B4A) with top-left double architectural white slashes (#FFFFFF)
/// - Official KTS palette: Gold (#E8A33D), Warm Cream (#F6F3EA), Terracotta (#D0662A), Slate (#8FA3AE),
///   Emerald (#14A36B), Royal Violet (#7E57D6), Cerulean Blue (#1E88D2)
/// Produces frozen HiDPI BitmapSources (192 DPI) shared identically by the AutoCAD 2026 Ribbon Tab ("KTS BIM")
/// and the 42 px vertical icon rail inside KTS BIM Studio.
/// </summary>
public static class KtsIcons
{
    private static readonly Dictionary<(KtsIconKind, int), BitmapSource> Cache = new();

    // Official MCP_Sketchup / KTS Suite Palette
    private static readonly SolidColorBrush BadgeNavy   = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x24, 0x3B, 0x4A))); // #243B4A
    private static readonly SolidColorBrush BadgeRim    = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x41, 0x5E, 0x72))); // subtle rim on dark AutoCAD ribbon
    private static readonly SolidColorBrush PureWhite   = Freeze(new SolidColorBrush(MediaColor.FromRgb(0xFF, 0xFF, 0xFF))); // #FFFFFF
    private static readonly SolidColorBrush Gold        = Freeze(new SolidColorBrush(MediaColor.FromRgb(0xE8, 0xA3, 0x3D))); // #E8A33D
    private static readonly SolidColorBrush WarmCream   = Freeze(new SolidColorBrush(MediaColor.FromRgb(0xF6, 0xF3, 0xEA))); // #F6F3EA
    private static readonly SolidColorBrush Parchment   = Freeze(new SolidColorBrush(MediaColor.FromRgb(0xF3, 0xE1, 0xC2))); // #F3E1C2
    private static readonly SolidColorBrush Terracotta  = Freeze(new SolidColorBrush(MediaColor.FromRgb(0xD0, 0x66, 0x2A))); // #D0662A
    private static readonly SolidColorBrush CoolSlate   = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x8F, 0xA3, 0xAE))); // #8FA3AE
    private static readonly SolidColorBrush Emerald     = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x14, 0xA3, 0x6B))); // #14A36B
    private static readonly SolidColorBrush Violet      = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x7E, 0x57, 0xD6))); // #7E57D6
    private static readonly SolidColorBrush Cerulean    = Freeze(new SolidColorBrush(MediaColor.FromRgb(0x1E, 0x88, 0xD2))); // #1E88D2

    // Exact MCP_Sketchup 32x32 base octagon badge & double diagonal corner slashes
    private static readonly Geometry BaseOctagonGeo = FreezeGeo("M6.2,1 H23.2 L31,8.8 V23.2 L23.2,31 H8.8 L1,23.2 V6.2 Z");
    private static readonly Geometry CornerSlashGeo = FreezeGeo("M8.4,1 H11 L1,11 V8.4 Z M13.6,1 H16.2 L1,16.2 V13.6 Z");

    public static ImageSource GetRibbonLarge(KtsIconKind kind) => GetBitmap(kind, 32);
    public static ImageSource GetRibbonSmall(KtsIconKind kind) => GetBitmap(kind, 16);
    public static ImageSource GetRailIcon(KtsIconKind kind) => GetBitmap(kind, 24);

    public static BitmapSource GetBitmap(KtsIconKind kind, int dipSize)
    {
        var key = (kind, dipSize);
        if (Cache.TryGetValue(key, out var cached)) return cached;

        // Render at 2x (192 DPI) for crisp HiDPI scaling in AutoCAD 2026 Ribbon & WPF PaletteSet
        const double dpi = 192.0;
        int pixelSize = dipSize * 2;
        double scale = dipSize / 32.0;

        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            dc.PushTransform(new ScaleTransform(scale, scale));
            DrawBadgeBase(dc);
            DrawGlyph(dc, kind);
            dc.Pop();
        }

        var bmp = new RenderTargetBitmap(pixelSize, pixelSize, dpi, dpi, PixelFormats.Pbgra32);
        bmp.Render(visual);
        bmp.Freeze();
        Cache[key] = bmp;
        return bmp;
    }

    private static void DrawBadgeBase(DrawingContext dc)
    {
        var rimPen = MakePen(BadgeRim, 0.8);
        dc.DrawGeometry(BadgeNavy, rimPen, BaseOctagonGeo);
        dc.DrawGeometry(PureWhite, null, CornerSlashGeo);
    }

    private static void DrawGlyph(DrawingContext dc, KtsIconKind kind)
    {
        switch (kind)
        {
            case KtsIconKind.Studio:
                // KTS BIM Studio Panel: Cerulean vertical icon rail + Warm Cream & Gold panel bars
                dc.DrawRoundedRectangle(Cerulean, null, new Rect(7.2, 9.0, 5.2, 16.0), 1.2, 1.2);
                dc.DrawRectangle(PureWhite, null, new Rect(8.7, 11.2, 2.2, 2.0));
                dc.DrawRectangle(Gold, null, new Rect(8.7, 15.8, 2.2, 2.0));
                dc.DrawRectangle(PureWhite, null, new Rect(8.7, 20.4, 2.2, 2.0));
                dc.DrawRoundedRectangle(WarmCream, null, new Rect(13.8, 9.0, 11.2, 4.2), 1.0, 1.0);
                dc.DrawRoundedRectangle(Gold, null, new Rect(13.8, 14.9, 11.2, 4.2), 1.0, 1.0);
                dc.DrawRoundedRectangle(CoolSlate, null, new Rect(13.8, 20.8, 8.2, 4.2), 1.0, 1.0);
                break;

            case KtsIconKind.Layers:
                // 58 Layer BIM: 3 stacked isometric planes (CoolSlate -> WarmCream -> Gold top)
                DrawPolygon(dc, CoolSlate, null, new(16.2, 16.8), new(25.2, 21.4), new(16.2, 26.0), new(7.2, 21.4));
                DrawPolygon(dc, WarmCream, MakePen(BadgeNavy, 0.8), new(16.2, 12.6), new(25.2, 17.2), new(16.2, 21.8), new(7.2, 17.2));
                DrawPolygon(dc, Gold, MakePen(BadgeNavy, 0.8), new(16.2, 8.4), new(25.2, 13.0), new(16.2, 17.6), new(7.2, 13.0));
                break;

            case KtsIconKind.Draft:
                // Direct sibling of MCP_Sketchup plan.svg: Gold floorplan walls + crisp White 90° door swing
                dc.DrawGeometry(null, MakePen(Gold, 2.6, PenLineCap.Square, PenLineJoin.Miter),
                    FreezeGeo("M13,24 H8 V9 H24 V24 H20 M16,9 V15"));
                dc.DrawGeometry(null, MakePen(PureWhite, 1.6),
                    FreezeGeo("M13,24 V17 A7,7 0 0 1 20,24"));
                break;

            case KtsIconKind.Library:
                // Kho Block BIM: 2x2 architectural block tiles in KTS warm palette + Gold Dynamic diamond
                dc.DrawRoundedRectangle(WarmCream, null, new Rect(7.6, 8.6, 7.6, 7.6), 1.2, 1.2);
                dc.DrawRoundedRectangle(Gold, null, new Rect(17.0, 8.6, 7.6, 7.6), 1.2, 1.2);
                dc.DrawRoundedRectangle(Terracotta, null, new Rect(7.6, 18.0, 7.6, 7.6), 1.2, 1.2);
                dc.DrawRoundedRectangle(CoolSlate, null, new Rect(17.0, 18.0, 7.6, 7.6), 1.2, 1.2);
                // Crisp Dynamic Block diamond mark inside Gold tile
                DrawPolygon(dc, BadgeNavy, null, new(20.8, 10.3), new(22.9, 12.4), new(20.8, 14.5), new(18.7, 12.4));
                // Basepoint crosshair inside top-left cream tile
                dc.DrawLine(MakePen(BadgeNavy, 1.2), new MediaPoint(11.4, 10.3), new MediaPoint(11.4, 14.5));
                dc.DrawLine(MakePen(BadgeNavy, 1.2), new MediaPoint(9.3, 12.4), new MediaPoint(13.5, 12.4));
                break;

            case KtsIconKind.Audit:
                // Direct sibling of MCP_Sketchup auto.svg: Royal Violet inner octagon + bold White check + bolt
                dc.DrawGeometry(Violet, null, FreezeGeo("M11.6,8.4 H19.8 L24.2,12.8 V21.0 L19.8,25.4 H11.6 L7.2,21.0 V12.8 Z"));
                dc.DrawGeometry(null, MakePen(PureWhite, 3.0), FreezeGeo("M10.8,16.8 L14.7,20.8 L21.6,13.4"));
                dc.DrawGeometry(PureWhite, MakePen(BadgeNavy, 0.9), FreezeGeo("M27.2,3.6 L21.6,10.4 H24.7 L23.2,15.2 L29.0,8.6 H25.8 Z"));
                break;

            case KtsIconKind.Mcp:
                // Direct sibling of MCP_Sketchup connect.svg: 3-face isometric cube + Emerald live dot
                dc.DrawGeometry(WarmCream, null, FreezeGeo("M16.2,7.4 L24.6,12 L16.2,16.7 L7.8,12 Z"));
                dc.DrawGeometry(BadgeNavy, null, FreezeGeo("M16.2,9.9 L20,12 L16.2,14.1 L12.4,12 Z"));
                dc.DrawGeometry(Terracotta, null, FreezeGeo("M7.8,13 L15.7,17.5 V26.4 L7.8,22 Z"));
                dc.DrawGeometry(CoolSlate, null, FreezeGeo("M24.6,13 L16.7,17.5 V26.4 L24.6,22 Z"));
                dc.DrawEllipse(Emerald, null, new MediaPoint(16.2, 16.9), 2.3, 2.3);
                break;

            case KtsIconKind.Undo:
                // Sibling of MCP_Sketchup reload.svg: Cerulean circle + crisp White undo arrow
                dc.DrawEllipse(Cerulean, null, new MediaPoint(16.2, 16.6), 8.6, 8.6);
                dc.DrawGeometry(null, MakePen(PureWhite, 2.4), FreezeGeo("M14.2,12.2 L10.2,15.8 L14.2,19.4"));
                dc.DrawGeometry(null, MakePen(PureWhite, 2.4), FreezeGeo("M11.2,15.8 H18.4 A3.8,3.8 0 0 1 22.2,19.6 V21.2"));
                break;

            case KtsIconKind.Collapse:
                // Gold + White double chevron right (collapse drawer)
                dc.DrawGeometry(null, MakePen(PureWhite, 2.5), FreezeGeo("M10.5,10.5 L16.0,16.0 L10.5,21.5"));
                dc.DrawGeometry(null, MakePen(Gold, 2.5), FreezeGeo("M17.0,10.5 L22.5,16.0 L17.0,21.5"));
                break;

            case KtsIconKind.Expand:
                // Gold + White double chevron left (expand drawer)
                dc.DrawGeometry(null, MakePen(Gold, 2.5), FreezeGeo("M15.0,10.5 L9.5,16.0 L15.0,21.5"));
                dc.DrawGeometry(null, MakePen(PureWhite, 2.5), FreezeGeo("M21.5,10.5 L16.0,16.0 L21.5,21.5"));
                break;
        }
    }

    private static Geometry FreezeGeo(string pathData)
    {
        var g = Geometry.Parse(pathData);
        g.Freeze();
        return g;
    }

    private static MediaPen MakePen(
        MediaBrush brush,
        double thickness,
        PenLineCap cap = PenLineCap.Round,
        PenLineJoin join = PenLineJoin.Round)
    {
        var p = new MediaPen(brush, thickness)
        {
            StartLineCap = cap,
            EndLineCap = cap,
            LineJoin = join
        };
        p.Freeze();
        return p;
    }

    private static T Freeze<T>(T freezable) where T : Freezable
    {
        freezable.Freeze();
        return freezable;
    }

    private static void DrawPolygon(DrawingContext dc, MediaBrush? fill, MediaPen? stroke, params MediaPoint[] pts)
    {
        if (pts.Length < 3) return;
        var g = new StreamGeometry();
        using (var ctx = g.Open())
        {
            ctx.BeginFigure(pts[0], fill is not null, true);
            for (int i = 1; i < pts.Length; i++) ctx.LineTo(pts[i], true, true);
        }
        g.Freeze();
        dc.DrawGeometry(fill, stroke, g);
    }
}
