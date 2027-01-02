using System.Windows.Input;
using Autodesk.AutoCAD.Windows;
using Autodesk.Windows;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;

namespace KtsData.AutoCadMcp.Bridge.UI;

/// <summary>
/// Manages the singleton dockable WPF PaletteSet ("KTS BIM Studio") and the native AutoCAD 2026
/// Ribbon Tab ("KTS BIM"). Fails gracefully in headless accoreconsole sessions.
/// </summary>
public static class KtsPaletteHost
{
    private static readonly Guid PaletteGuid = new("D2A87E62-9E44-4B9B-A54C-7C0B92E7F401");
    private static PaletteSet? _paletteSet;
    private static KtsBimPaletteControl? _control;
    private static bool _ribbonBuilt;
    private static int _expandedWidth = 392;
    private static Func<string>? _pendingCadAction;
    private static Action<string>? _pendingStatusCallback;

    /// <summary>
    /// Dispatches an interactive CAD action cleanly into AutoCAD's native Modal Command Context
    /// (via _KTSRUNPENDING), preventing WPF-to-AutoCAD focus/OLE deadlocks and ensuring OSNAP,
    /// ORTHO, Jig preview, Esc cancel, and Undo work 100% natively.
    /// </summary>
    public static void DispatchCadAction(Func<string> action, Action<string> onStatus, bool preservePickSet = false)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        if (doc is null)
        {
            onStatus("Chưa có bản vẽ AutoCAD nào đang mở.");
            return;
        }
        _pendingCadAction = action;
        _pendingStatusCallback = onStatus;
        string prefix = preservePickSet ? string.Empty : "\x03\x03";
        doc.SendStringToExecute($"{prefix}_KTSRUNPENDING ", true, false, false);
    }

    public static void ExecutePendingCadAction()
    {
        var action = _pendingCadAction;
        var cb = _pendingStatusCallback;
        _pendingCadAction = null;
        _pendingStatusCallback = null;
        if (action is null) return;

        try
        {
            string msg = action();
            cb?.Invoke(msg);
            AcadApp.DocumentManager.MdiActiveDocument?.Editor.WriteMessage($"\n[KTS] {msg}\n");
        }
        catch (Exception ex)
        {
            string err = $"Lỗi: {ex.Message}";
            cb?.Invoke(err);
            AcadApp.DocumentManager.MdiActiveDocument?.Editor.WriteMessage($"\n[KTS] {err}\n");
        }
    }

    public static void ShowPalette(Func<DocumentRouter?> routerProvider, string? initialTab = null)
    {
        if (_paletteSet is null || _control is null)
        {
            _control = new KtsBimPaletteControl(routerProvider);
            _paletteSet = new PaletteSet("KTS BIM Studio", PaletteGuid)
            {
                Style = PaletteSetStyles.ShowAutoHideButton
                      | PaletteSetStyles.ShowCloseButton
                      | PaletteSetStyles.ShowPropertiesMenu,
                MinimumSize = new System.Drawing.Size(58, 420),
                Size = new System.Drawing.Size(_expandedWidth, 720),
                DockEnabled = DockSides.Left | DockSides.Right | DockSides.None
            };
            _control.CollapseToggled += collapsed =>
            {
                if (_paletteSet is null) return;
                try
                {
                    if (collapsed)
                    {
                        if (_paletteSet.Size.Width > 120)
                            _expandedWidth = _paletteSet.Size.Width;
                        _paletteSet.Size = new System.Drawing.Size(58, _paletteSet.Size.Height);
                    }
                    else
                    {
                        _paletteSet.Size = new System.Drawing.Size(Math.Max(_expandedWidth, 360), _paletteSet.Size.Height);
                    }
                }
                catch { /* ignore if host restricts resize while docked */ }
            };
            _paletteSet.AddVisual("KTS BIM", _control);
        }

        if (!string.IsNullOrEmpty(initialTab))
            _control.SwitchToTab(initialTab);

        _paletteSet.Visible = true;
        _paletteSet.KeepFocus = false;
    }

    public static void TogglePalette(Func<DocumentRouter?> routerProvider)
    {
        if (_paletteSet is not null && _paletteSet.Visible)
            _paletteSet.Visible = false;
        else
            ShowPalette(routerProvider);
    }

    public static void EnsureRibbonTabDeferred()
    {
        if (_ribbonBuilt) return;
        if (string.Equals(Environment.GetEnvironmentVariable("AUTOCAD_MCP_NO_UI"), "1", StringComparison.OrdinalIgnoreCase))
            return;

        try
        {
            if (ComponentManager.Ribbon is not null)
            {
                BuildRibbonTab();
            }
            else
            {
                ComponentManager.ItemInitialized += OnRibbonInitialized;
            }
        }
        catch
        {
            // Headless accoreconsole or unsupported host — ignore UI safely
        }
    }

    private static void OnRibbonInitialized(object? sender, RibbonItemEventArgs e)
    {
        try
        {
            if (ComponentManager.Ribbon is null) return;
            ComponentManager.ItemInitialized -= OnRibbonInitialized;
            BuildRibbonTab();
        }
        catch { /* ignore */ }
    }

    private static void BuildRibbonTab()
    {
        if (_ribbonBuilt) return;
        var ribbon = ComponentManager.Ribbon;
        if (ribbon is null) return;

        const string tabId = "KTS_BIM_RIBBON_TAB";
        if (ribbon.Tabs.Any(t => string.Equals(t.Id, tabId, StringComparison.OrdinalIgnoreCase)))
        {
            _ribbonBuilt = true;
            return;
        }

        var tab = new RibbonTab
        {
            Title = "KTS BIM",
            Id = tabId
        };

        // Panel 1: Chuẩn hóa BIM
        var pStd = MakePanel("Chuẩn hóa BIM",
            MakeCmdButton("KTS_RIB_UI", "KTS Studio\n(Panel)", "KTSUI", KtsIconKind.Studio, "Mở/Ẩn bảng KTS BIM Studio (Icon Rail dọc 42px)"),
            MakeCmdButton("KTS_RIB_LAY", "58 Layer\nBIM", "KTSLAYERS", KtsIconKind.Layers, "Mở quản lý 58 Layer BIM & đổi nét in A0–A2 / A3–A4"));

        // Panel 2: Vẽ nhanh KTS
        var pDraft = MakePanel("Vẽ nhanh KTS",
            MakeCmdButton("KTS_RIB_WALL", "Vẽ Tường\n& Cửa", "KTSWALL", KtsIconKind.Draft, "Mở bộ công cụ Vẽ Kiến trúc (Tường, Cắt cửa, Trục/Cột, Thang, Phòng)"));

        // Panel 3: Kho Thư viện Block
        var pLib = MakePanel("Kho Block BIM",
            MakeCmdButton("KTS_RIB_LIB", "Thư viện\nBlock", "KTSLIB", KtsIconKind.Library, "Duyệt & chèn 1.744 block chuẩn BIM (0 layer rác)"));

        // Panel 4: Kiểm lỗi & AI MCP
        var pQa = MakePanel("Kiểm lỗi & AI",
            MakeCmdButton("KTS_RIB_CHK", "Soi lỗi\n& Excel", "KTSCHECK", KtsIconKind.Audit, "Quét lỗi va chạm, Zoom tới lỗi và xuất Excel BIM"),
            MakeCmdButton("KTS_RIB_MCP", "Trạng thái\nMCP", "MCPSTATUS", KtsIconKind.Mcp, "Kiểm tra kết nối cầu nối AI (Claude / ChatGPT / Antigravity)"));

        tab.Panels.Add(pStd);
        tab.Panels.Add(pDraft);
        tab.Panels.Add(pLib);
        tab.Panels.Add(pQa);
        ribbon.Tabs.Add(tab);
        _ribbonBuilt = true;
    }

    private static RibbonPanel MakePanel(string title, params RibbonButton[] buttons)
    {
        var src = new RibbonPanelSource { Title = title };
        foreach (var b in buttons) src.Items.Add(b);
        return new RibbonPanel { Source = src };
    }

    private static RibbonButton MakeCmdButton(string id, string text, string commandName, KtsIconKind iconKind, string tooltip)
    {
        return new RibbonButton
        {
            Id = id,
            Text = text,
            ShowText = true,
            ShowImage = true,
            LargeImage = KtsIcons.GetRibbonLarge(iconKind),
            Image = KtsIcons.GetRibbonSmall(iconKind),
            Orientation = System.Windows.Controls.Orientation.Vertical,
            Size = RibbonItemSize.Large,
            ToolTip = tooltip,
            CommandParameter = commandName,
            CommandHandler = new AcadRelayCommand(commandName)
        };
    }

    private sealed class AcadRelayCommand(string cmd) : ICommand
    {
        public event EventHandler? CanExecuteChanged { add { } remove { } }
        public bool CanExecute(object? parameter) => true;
        public void Execute(object? parameter)
        {
            var doc = AcadApp.DocumentManager.MdiActiveDocument;
            doc?.SendStringToExecute($"{cmd} ", true, false, false);
        }
    }
}
