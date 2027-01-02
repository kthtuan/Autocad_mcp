using System.Runtime.InteropServices;
using Autodesk.AutoCAD.DatabaseServices;
using Autodesk.AutoCAD.EditorInput;
using Autodesk.AutoCAD.Geometry;
using Autodesk.AutoCAD.GraphicsInterface;
using Autodesk.AutoCAD.Windows;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;
using AcadPolyline = Autodesk.AutoCAD.DatabaseServices.Polyline;
using WinForms = System.Windows.Forms;

namespace KtsData.AutoCadMcp.Bridge.UI;

/// <summary>
/// Live AutoCAD DrawJig for architectural wall-chain drafting.
/// Dynamically previews the exact double-line wall thickness (e.g. 220 mm), mitered corners,
/// closing return segment (when closed), and centerline on every mouse movement.
/// Supports OSNAP, ORTHO (F8), POLAR (F10), direct distance entry, plus [Close/Undo] keywords.
/// </summary>
public sealed class KtsWallChainJig : DrawJig
{
    private readonly List<Point2d> _committedPts;
    private readonly double _thicknessMm;
    private readonly string _alignment;
    private readonly bool _closedMode;
    private Point3d _currentPt;

    public string? LastKeyword { get; private set; }
    public Point3d PickedPoint => _currentPt;

    public KtsWallChainJig(List<Point2d> committedPts, double thicknessMm, string alignment, bool closedMode)
    {
        _committedPts = committedPts;
        _thicknessMm = thicknessMm;
        _alignment = alignment;
        _closedMode = closedMode;
        var last = committedPts[^1];
        _currentPt = new Point3d(last.X, last.Y, 0);
    }

    protected override SamplerStatus Sampler(JigPrompts prompts)
    {
        LastKeyword = null;
        var last = _committedPts[^1];
        var opts = new JigPromptPointOptions(
            $"\n[KTS WALL {_thicknessMm:0}mm] Chọn điểm tiếp theo ({_committedPts.Count} đỉnh, Enter để xong): ")
        {
            BasePoint = new Point3d(last.X, last.Y, 0),
            UseBasePoint = true,
            UserInputControls =
                UserInputControls.Accept3dCoordinates
                | UserInputControls.NullResponseAccepted
                | UserInputControls.GovernedByOrthoMode
                | UserInputControls.GovernedByUCSDetect
        };
        opts.Keywords.Add("Close", "C", "Close (Đóng kín)");
        if (_committedPts.Count >= 2)
            opts.Keywords.Add("Undo", "U", "Undo (Lùi 1 đỉnh)");

        var res = prompts.AcquirePoint(opts);
        if (res.Status == PromptStatus.Keyword)
        {
            LastKeyword = res.StringResult;
            return SamplerStatus.OK;
        }
        if (res.Status != PromptStatus.OK)
            return SamplerStatus.Cancel;

        if (res.Value.DistanceTo(_currentPt) < 1e-3)
            return SamplerStatus.NoChange;

        _currentPt = res.Value;
        return SamplerStatus.OK;
    }

    protected override bool WorldDraw(WorldDraw draw)
    {
        var livePts = new List<Point2d>(_committedPts.Count + 1);
        livePts.AddRange(_committedPts);
        var cur2 = new Point2d(_currentPt.X, _currentPt.Y);
        if (cur2.GetDistanceTo(_committedPts[^1]) >= 1.0)
            livePts.Add(cur2);

        if (livePts.Count < 2) return true;

        bool previewClosed = _closedMode && livePts.Count >= 3;
        (double leftOff, double rightOff) = _alignment switch
        {
            "left" => (_thicknessMm, 0.0),
            "right" => (0.0, -_thicknessMm),
            _ => (_thicknessMm * 0.5, -_thicknessMm * 0.5)
        };

        var leftPts = KtsCadActions.ComputeWallOffsetChain(livePts, leftOff, previewClosed);
        var rightPts = KtsCadActions.ComputeWallOffsetChain(livePts, rightOff, previewClosed);

        // 1. Draw crisp bright yellow (ACI 2) live double-line wall outline
        draw.SubEntityTraits.Color = 2;
        if (!previewClosed)
        {
            using var pl = new AcadPolyline();
            int idx = 0;
            foreach (var p in leftPts) pl.AddVertexAt(idx++, p, 0, 0, 0);
            for (int i = rightPts.Count - 1; i >= 0; i--) pl.AddVertexAt(idx++, rightPts[i], 0, 0, 0);
            pl.Closed = true;
            draw.Geometry.Draw(pl);
        }
        else
        {
            foreach (var ring in new[] { leftPts, rightPts })
            {
                using var pl = new AcadPolyline();
                for (int i = 0; i < ring.Count; i++) pl.AddVertexAt(i, ring[i], 0, 0, 0);
                pl.Closed = true;
                draw.Geometry.Draw(pl);
            }
        }

        // 2. Draw subtle cyan centerline & live segment indicator (ACI 4)
        draw.SubEntityTraits.Color = 4;
        using (var cl = new AcadPolyline())
        {
            for (int i = 0; i < livePts.Count; i++) cl.AddVertexAt(i, livePts[i], 0, 0, 0);
            cl.Closed = previewClosed;
            draw.Geometry.Draw(cl);
        }

        return true;
    }
}

/// <summary>
/// Live AutoCAD EntityJig showing the real BlockReference moving smoothly under the user's cursor
/// before clicking to place (supports OSNAP, ORTHO, exact placement).
/// </summary>
public sealed class KtsBlockInsertJig : EntityJig
{
    private Point3d _position;
    private readonly string _blockName;

    public Point3d Position => _position;

    public KtsBlockInsertJig(BlockReference br, string blockName) : base(br)
    {
        _position = br.Position;
        _blockName = blockName;
    }

    protected override SamplerStatus Sampler(JigPrompts prompts)
    {
        var opts = new JigPromptPointOptions($"\n[KTS LIB] Chọn điểm chèn block '{_blockName}' (Esc để hủy): ")
        {
            UserInputControls =
                UserInputControls.Accept3dCoordinates
                | UserInputControls.GovernedByOrthoMode
                | UserInputControls.GovernedByUCSDetect
        };
        var res = prompts.AcquirePoint(opts);
        if (res.Status != PromptStatus.OK) return SamplerStatus.Cancel;
        if (res.Value.DistanceTo(_position) < 1e-4) return SamplerStatus.NoChange;
        _position = res.Value;
        return SamplerStatus.OK;
    }

    protected override bool Update()
    {
        ((BlockReference)Entity).Position = _position;
        return true;
    }
}

/// <summary>
/// Native AutoCAD Drag-and-Drop target: allows dragging ANY block card from the WPF KTS BIM Studio
/// palette directly onto AutoCAD ModelSpace and dropping it cleanly at the cursor WCS coordinate
/// with zero stray layer leak.
/// </summary>
public sealed class KtsBlockDropTarget : DropTarget
{
    private readonly BlockListViewItem _item;
    private readonly double _scale;
    private readonly double _rotationDeg;
    private readonly Action<string> _onStatus;

    [StructLayout(LayoutKind.Sequential)]
    private struct NativePoint { public int X; public int Y; }

    [DllImport("user32.dll")]
    private static extern bool ScreenToClient(IntPtr hWnd, ref NativePoint lpPoint);

    public KtsBlockDropTarget(BlockListViewItem item, double scale, double rotationDeg, Action<string> onStatus)
    {
        _item = item;
        _scale = scale > 0 ? scale : 1.0;
        _rotationDeg = rotationDeg;
        _onStatus = onStatus;
    }

    public override void OnDrop(WinForms.DragEventArgs e)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null) return;

        try
        {
            var ed = doc.Editor;
            Point3d dropWcs = Point3d.Origin;
            bool converted = false;

            try
            {
                var pt = new NativePoint { X = e.X, Y = e.Y };
                if (ScreenToClient(doc.Window.Handle, ref pt))
                {
                    int vpNum = Convert.ToInt32(AcadApp.GetSystemVariable("CVPORT"));
                    dropWcs = ed.PointToWorld(new System.Drawing.Point(pt.X, pt.Y), vpNum);
                    dropWcs = new Point3d(dropWcs.X, dropWcs.Y, 0.0);
                    converted = true;
                }
            }
            catch { /* fallback below */ }

            string msg = converted
                ? KtsCadActions.InsertLibraryBlockAtPoint(_item.DwgPath, _item.Name, _item.DefaultLayer, dropWcs, _scale, _rotationDeg)
                : KtsCadActions.InsertLibraryBlockInteractive(_item.DwgPath, _item.Name, _item.DefaultLayer, _scale, _rotationDeg, false);

            _onStatus(msg);
        }
        catch (Exception ex)
        {
            _onStatus($"Lỗi kéo thả block: {ex.Message}");
        }
    }
}
