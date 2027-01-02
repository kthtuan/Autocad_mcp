using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;
using MediaBrushes = System.Windows.Media.Brushes;
using MediaColor = System.Windows.Media.Color;
using WpfPoint = System.Windows.Point;
using WinForms = System.Windows.Forms;

namespace KtsData.AutoCadMcp.Bridge.UI;

public sealed class StandardLayerRow
{
    public string Name { get; set; } = string.Empty;
    public string DescriptionVi { get; set; } = string.Empty;
    public string ColorHex { get; set; } = "#CBD5E1";
    public System.Windows.Media.Brush ColorBrush =>
        (System.Windows.Media.Brush)(new BrushConverter().ConvertFromString(ColorHex) ?? MediaBrushes.LightGray);
    public string LineweightDisplay { get; set; } = "0.15";
}

public partial class KtsBimPaletteControl : System.Windows.Controls.UserControl
{
    private readonly KtsPluginSettings _settings;
    private readonly Func<DocumentRouter?> _routerProvider;
    private readonly List<BlockListViewItem> _allBlocks = new();
    private readonly Queue<(string DwgPath, List<BlockListViewItem> Batch)> _thumbQueue = new();
    private readonly DispatcherTimer _thumbTimer;
    private string _selectedCategory = "all";
    private int _visibleBlockLimit = 60;
    private bool _useA3Profile;
    private bool _isCollapsed;
    private WpfPoint _dragStartPoint;
    private BlockListViewItem? _dragCandidate;

    public event Action<bool>? CollapseToggled;

    public KtsBimPaletteControl(Func<DocumentRouter?> routerProvider)
    {
        InitializeComponent();
        _routerProvider = routerProvider;
        _settings = KtsPluginSettings.Load();
        _useA3Profile = string.Equals(_settings.PlotProfile, "A3_A4", StringComparison.OrdinalIgnoreCase);

        _thumbTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(45)
        };
        _thumbTimer.Tick += OnThumbTimerTick;

        TxtLibraryRoot.Text = _settings.LibraryRoot;
        TxtWallThk.Text = _settings.DefaultWallThicknessMm.ToString("0", CultureInfo.InvariantCulture);
        TxtOpenW.Text = _settings.DefaultOpeningWidthMm.ToString("0", CultureInfo.InvariantCulture);
        TxtStairH.Text = _settings.DefaultStairHeightMm.ToString("0", CultureInfo.InvariantCulture);
        TxtStairN.Text = _settings.DefaultStairSteps.ToString(CultureInfo.InvariantCulture);

        UpdatePlotButtons();
        UpdateStairCalc();
        AssignRailIcons();
        LoadLibraryManifest();
        PopulateLayerList();
        RefreshMcpStatus();
        SwitchToTab("draft");
    }

    private void AssignRailIcons()
    {
        ImgRailLib.Source = KtsIcons.GetRailIcon(KtsIconKind.Library);
        ImgRailDraft.Source = KtsIcons.GetRailIcon(KtsIconKind.Draft);
        ImgRailLayer.Source = KtsIcons.GetRailIcon(KtsIconKind.Layers);
        ImgRailQa.Source = KtsIcons.GetRailIcon(KtsIconKind.Audit);
        ImgRailAi.Source = KtsIcons.GetRailIcon(KtsIconKind.Mcp);
        ImgRailUndo.Source = KtsIcons.GetRailIcon(KtsIconKind.Undo);
        ImgRailCollapse.Source = KtsIcons.GetRailIcon(KtsIconKind.Collapse);
    }

    public void SwitchToTab(string tabId)
    {
        if (_isCollapsed) SetCollapsed(false);

        PaneLib.Visibility = tabId == "lib" ? Visibility.Visible : Visibility.Collapsed;
        PaneDraft.Visibility = tabId == "draft" ? Visibility.Visible : Visibility.Collapsed;
        PaneLayer.Visibility = tabId == "layer" ? Visibility.Visible : Visibility.Collapsed;
        PaneQa.Visibility = tabId == "qa" ? Visibility.Visible : Visibility.Collapsed;
        PaneAi.Visibility = tabId == "ai" ? Visibility.Visible : Visibility.Collapsed;

        HighlightRail(RailBtnLib, tabId == "lib");
        HighlightRail(RailBtnDraft, tabId == "draft");
        HighlightRail(RailBtnLayer, tabId == "layer");
        HighlightRail(RailBtnQa, tabId == "qa");
        HighlightRail(RailBtnAi, tabId == "ai");

        (TxtHeaderTitle.Text, TxtHeaderSub.Text) = tabId switch
        {
            "lib" => ("Thư viện Block BIM", "6 danh mục · Đọc chung library_manifest.json"),
            "layer" => ("Quản lý 58 Layer BIM", "ISO 13567 · Chống PURGE · A0–A2 / A3–A4"),
            "qa" => ("Kiểm lỗi & Xuất Excel", "Quét va chạm · Zoom thẳng vị trí lỗi"),
            "ai" => ("AI Bridge & Cài đặt", "MCP Pipe · Chế độ bảo vệ · Kho Thư viện"),
            _ => ("Vẽ Kiến trúc (KTS)", "Nhập số tùy chỉnh · 6 nhóm công cụ trực tiếp")
        };

        if (tabId == "lib") QueueMissingThumbnailsForCurrentList();
        if (tabId == "layer") RefreshLayerHealth();
        if (tabId == "ai") RefreshMcpStatus();
    }

    private static void HighlightRail(System.Windows.Controls.Button btn, bool active)
    {
        btn.Background = active ? new SolidColorBrush(MediaColor.FromArgb(64, 232, 163, 61)) : MediaBrushes.Transparent;
        btn.BorderBrush = active ? new SolidColorBrush(MediaColor.FromRgb(232, 163, 61)) : MediaBrushes.Transparent;
    }

    private void OnSwitchTab(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button { Tag: string tag })
            SwitchToTab(tag);
    }

    private void OnToggleCollapseClick(object sender, RoutedEventArgs e) => SetCollapsed(!_isCollapsed);

    private void SetCollapsed(bool collapsed)
    {
        _isCollapsed = collapsed;
        DrawerHost.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        ColDrawer.Width = collapsed ? new GridLength(0) : new GridLength(1, GridUnitType.Star);
        ImgRailCollapse.Source = KtsIcons.GetRailIcon(collapsed ? KtsIconKind.Expand : KtsIconKind.Collapse);
        BtnToggleCollapse.ToolTip = collapsed
            ? "Mở rộng ngăn điều khiển KTS BIM Studio"
            : "Thu gọn bảng về thanh Icon dọc 42px";
        CollapseToggled?.Invoke(collapsed);
    }

    private void SetStatus(string msg) => TxtStatus.Text = msg;

    private void RunCadAction(Func<string> action)
    {
        try
        {
            // Return focus to AutoCAD editor so interactive GetPoint/GetEntity works smoothly
            var doc = Autodesk.AutoCAD.ApplicationServices.Application.DocumentManager.MdiActiveDocument;
            if (doc is not null)
                Autodesk.AutoCAD.Internal.Utils.SetFocusToDwgView();
            var result = action();
            SetStatus(result);
        }
        catch (Exception ex)
        {
            SetStatus($"Lỗi: {ex.Message}");
        }
    }

    // --- PLOT PROFILE ---
    private void UpdatePlotButtons()
    {
        BtnPlotA0.Background = !_useA3Profile ? new SolidColorBrush(MediaColor.FromRgb(59, 130, 246)) : new SolidColorBrush(MediaColor.FromRgb(29, 33, 40));
        BtnPlotA0.Foreground = !_useA3Profile ? MediaBrushes.White : new SolidColorBrush(MediaColor.FromRgb(147, 157, 174));
        BtnPlotA3.Background = _useA3Profile ? new SolidColorBrush(MediaColor.FromRgb(59, 130, 246)) : new SolidColorBrush(MediaColor.FromRgb(29, 33, 40));
        BtnPlotA3.Foreground = _useA3Profile ? MediaBrushes.White : new SolidColorBrush(MediaColor.FromRgb(147, 157, 174));
        TxtPlotModeStat.Text = _useA3Profile ? "A3–A4" : "A0–A2";
        PopulateLayerList();
    }

    private void OnPlotA0Click(object sender, RoutedEventArgs e)
    {
        _useA3Profile = false;
        _settings.PlotProfile = "A0_A1_A2";
        _settings.Save();
        UpdatePlotButtons();
        RunCadAction(() => KtsCadActions.ApplyPlotProfile(false));
    }

    private void OnPlotA3Click(object sender, RoutedEventArgs e)
    {
        _useA3Profile = true;
        _settings.PlotProfile = "A3_A4";
        _settings.Save();
        UpdatePlotButtons();
        RunCadAction(() => KtsCadActions.ApplyPlotProfile(true));
    }

    // --- TAB 1: LIBRARY ---
    private void LoadLibraryManifest()
    {
        _allBlocks.Clear();
        try
        {
            var manifestPath = Path.Combine(_settings.LibraryRoot, "library_manifest.json");
            if (!File.Exists(manifestPath))
            {
                TxtLibCount.Text = "Chưa có manifest";
                LstBlocks.ItemsSource = null;
                return;
            }
            var manifest = JsonSerializer.Deserialize<LibraryManifestModel>(File.ReadAllText(manifestPath));
            if (manifest is null) return;

            foreach (var cat in manifest.Categories)
            {
                string code = cat.DwgFile.Length >= 2 ? cat.DwgFile[..2] : "00";
                string dwgPath = Path.Combine(_settings.LibraryRoot, cat.DwgFile);
                // Prefer updated _v2 file when present alongside open original
                if (code == "01")
                {
                    var v2 = Path.Combine(_settings.LibraryRoot, "01_KY_HIEU_KIEN_TRUC_MEP_v2.dwg");
                    if (File.Exists(v2)) dwgPath = v2;
                }
                foreach (var blk in cat.Blocks)
                {
                    _allBlocks.Add(new BlockListViewItem
                    {
                        Name = blk.Name,
                        CategoryId = code,
                        CategoryShort = cat.TitleVi.Length > 28 ? cat.TitleVi[..28] : cat.TitleVi,
                        DwgPath = dwgPath,
                        DefaultLayer = cat.DefaultLayer,
                        IsDynamic = blk.IsDynamic,
                        HasAttributes = blk.AttributeTags.Count > 0,
                        EntityCount = blk.EntityCount,
                        SuggestedScale = cat.SuggestedScaleToMm > 0 ? cat.SuggestedScaleToMm : 1.0
                    });
                }
            }
            FilterBlocks();
            SetStatus($"Đã nạp {_allBlocks.Count} block từ {Path.GetFileName(_settings.LibraryRoot)}.");
        }
        catch (Exception ex)
        {
            TxtLibCount.Text = "Lỗi manifest";
            SetStatus($"Lỗi đọc manifest: {ex.Message}");
        }
    }

    private void FilterBlocks()
    {
        if (TxtLibSearch is null || ChkDynamicOnly is null || LstBlocks is null || TxtLibCount is null) return;
        var q = (TxtLibSearch.Text ?? string.Empty).Trim();
        bool dynOnly = ChkDynamicOnly.IsChecked == true;
        var allMatched = _allBlocks.Where(b =>
            (_selectedCategory == "all" || b.CategoryId == _selectedCategory) &&
            (!dynOnly || b.IsDynamic) &&
            (string.IsNullOrEmpty(q) ||
             b.Name.Contains(q, StringComparison.OrdinalIgnoreCase) ||
             b.CategoryShort.Contains(q, StringComparison.OrdinalIgnoreCase) ||
             b.DefaultLayer.Contains(q, StringComparison.OrdinalIgnoreCase)))
            .ToList();

        var page = allMatched.Take(_visibleBlockLimit).ToList();
        foreach (var item in page)
        {
            if (item.Thumbnail is null)
                item.Thumbnail = KtsBlockThumbnailService.TryGetCachedThumbnail(item.DwgPath, item.Name);
        }

        LstBlocks.ItemsSource = page;
        TxtLibCount.Text = $"{page.Count} / {allMatched.Count} block";
        if (BtnLoadMoreBlocks is not null)
            BtnLoadMoreBlocks.Visibility = allMatched.Count > page.Count ? Visibility.Visible : Visibility.Collapsed;

        if (PaneLib.Visibility == Visibility.Visible)
            QueueMissingThumbnailsForCurrentList();
    }

    private void QueueMissingThumbnailsForCurrentList()
    {
        _thumbQueue.Clear();
        if (LstBlocks.ItemsSource is not IEnumerable<BlockListViewItem> current) return;

        var missingByDwg = current
            .Where(i => i.Thumbnail is null && File.Exists(i.DwgPath))
            .GroupBy(i => i.DwgPath, StringComparer.OrdinalIgnoreCase);

        foreach (var grp in missingByDwg)
            _thumbQueue.Enqueue((grp.Key, grp.ToList()));

        if (_thumbQueue.Count > 0 && !_thumbTimer.IsEnabled)
        {
            SetStatus("Đang tạo hình thu nhỏ CAD cho các block...");
            _thumbTimer.Start();
        }
    }

    private void OnThumbTimerTick(object? sender, EventArgs e)
    {
        if (_thumbQueue.Count == 0)
        {
            _thumbTimer.Stop();
            return;
        }
        var (dwgPath, batch) = _thumbQueue.Dequeue();
        try
        {
            int rendered = KtsBlockThumbnailService.RenderBatchForDwg(dwgPath, batch);
            if (_thumbQueue.Count == 0)
            {
                _thumbTimer.Stop();
                if (rendered > 0) SetStatus($"Đã nạp xong hình xem trước cho {rendered} block.");
            }
        }
        catch
        {
            // Keep UI responsive even if a DWG fails to read
        }
    }

    private void OnLibFilterChanged(object sender, EventArgs e)
    {
        _visibleBlockLimit = 60;
        FilterBlocks();
    }

    private void OnLibCatClick(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button { Tag: string cat })
        {
            _selectedCategory = cat;
            _visibleBlockLimit = 60;
            FilterBlocks();
        }
    }

    private void OnLoadMoreBlocksClick(object sender, RoutedEventArgs e)
    {
        _visibleBlockLimit += 60;
        FilterBlocks();
    }

    private void OnBlockListMouseDown(object sender, MouseButtonEventArgs e)
    {
        _dragStartPoint = e.GetPosition(LstBlocks);
        _dragCandidate = FindAncestorBlockItem(e.OriginalSource as DependencyObject);
    }

    private void OnBlockListMouseMove(object sender, System.Windows.Input.MouseEventArgs e)
    {
        if (e.LeftButton != MouseButtonState.Pressed || _dragCandidate is null) return;
        WpfPoint pos = e.GetPosition(LstBlocks);
        if (Math.Abs(pos.X - _dragStartPoint.X) < 6 && Math.Abs(pos.Y - _dragStartPoint.Y) < 6) return;

        var item = _dragCandidate;
        _dragCandidate = null;
        LstBlocks.SelectedItem = item;

        double scale = double.TryParse(TxtInsertScale.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var s) && s > 0 ? s : item.SuggestedScale;
        double rot = double.TryParse(TxtInsertRot.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var r) ? r : 0.0;

        try
        {
            SetStatus($"Đang kéo '{item.Name}' — thả trực tiếp vào vùng vẽ AutoCAD...");
            AcadApp.DoDragDrop(LstBlocks, item, System.Windows.DragDropEffects.Copy, new KtsBlockDropTarget(item, scale, rot, SetStatus));
        }
        catch (Exception ex)
        {
            SetStatus($"Lỗi kéo thả: {ex.Message}");
        }
    }

    private void OnBlockListDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (LstBlocks.SelectedItem is BlockListViewItem)
            OnInsertBlockClick(sender, e);
    }

    private static BlockListViewItem? FindAncestorBlockItem(DependencyObject? current)
    {
        while (current is not null)
        {
            if (current is ListBoxItem lbi && lbi.DataContext is BlockListViewItem item)
                return item;
            current = VisualTreeHelper.GetParent(current);
        }
        return null;
    }

    private void OnBlockSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (LstBlocks.SelectedItem is BlockListViewItem item)
        {
            TxtInsertScale.Text = item.SuggestedScale.ToString("0.###", CultureInfo.InvariantCulture);
            SetStatus($"Đã chọn: {item.Name} ({item.DefaultLayer})");
        }
    }

    private void OnInsertBlockClick(object sender, RoutedEventArgs e)
    {
        if (LstBlocks.SelectedItem is not BlockListViewItem item)
        {
            SetStatus("Hãy chọn 1 block trong danh sách trước.");
            return;
        }
        double scale = double.TryParse(TxtInsertScale.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var s) && s > 0 ? s : 1.0;
        double rot = double.TryParse(TxtInsertRot.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var r) ? r : 0.0;
        bool pickRot = ChkPickRot.IsChecked == true;
        RunCadAction(() => KtsCadActions.InsertLibraryBlockInteractive(item.DwgPath, item.Name, item.DefaultLayer, scale, rot, pickRot));
    }

    // --- TAB 2: ARCHITECTURAL DRAFTING ---
    private void OnWallThkChanged(object sender, TextChangedEventArgs e)
    {
        if (_settings is null) return;
        if (double.TryParse(TxtWallThk.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out double v))
        {
            _settings.DefaultWallThicknessMm = v;
        }
    }

    private void OnWallThkMinus(object sender, RoutedEventArgs e) => StepTextBox(TxtWallThk, -10, 50, 2000);
    private void OnWallThkPlus(object sender, RoutedEventArgs e) => StepTextBox(TxtWallThk, 10, 50, 2000);

    private void OnWallPresetClick(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button { Tag: string v }) TxtWallThk.Text = v;
    }

    private void OnOpenPresetClick(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button { Tag: string v }) TxtOpenW.Text = v;
    }

    private static void StepTextBox(System.Windows.Controls.TextBox tb, double delta, double min, double max)
    {
        if (!double.TryParse(tb.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out double cur)) cur = min;
        tb.Text = Math.Clamp(cur + delta, min, max).ToString("0", CultureInfo.InvariantCulture);
    }

    private void OnDrawWallClick(object sender, RoutedEventArgs e)
    {
        if (!double.TryParse(TxtWallThk.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out double thk))
        {
            SetStatus("Độ dày tường không hợp lệ."); return;
        }
        string align = (CmbWallAlign.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "center";
        string layer = (CmbWallLayer.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "auto";
        bool closed = ChkWallClosed.IsChecked == true;
        bool hatch = ChkWallHatch.IsChecked == true;
        bool wrapAsBlock = ChkWallAsBlock.IsChecked == true;
        _settings.DefaultWallThicknessMm = thk;
        _settings.Save();
        RunCadAction(() => KtsCadActions.DrawWallChainInteractive(thk, align, layer, closed, hatch, wrapAsBlock));
    }

    private void OnBlockSelectedClick(object sender, RoutedEventArgs e)
    {
        RunCadAction(KtsCadActions.BlockSelectedEntitiesInteractive);
    }

    private void OnPlaceOpeningClick(object sender, RoutedEventArgs e)
    {
        if (!double.TryParse(TxtOpenW.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out double w))
        {
            SetStatus("Bề rộng lỗ mở không hợp lệ."); return;
        }
        string kind = (CmbOpenKind.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "door";
        string sw = (CmbOpenSwing.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "L_S";
        bool swingLeft = sw.StartsWith("L");
        bool hingeStart = sw.EndsWith("S");
        string mark = TxtOpenMark.Text ?? string.Empty;
        _settings.DefaultOpeningWidthMm = w;
        _settings.Save();
        RunCadAction(() => KtsCadActions.PlaceOpeningInWallInteractive(w, kind, swingLeft, hingeStart, mark));
    }

    private void OnCreateGridOnlyClick(object sender, RoutedEventArgs e) => CreateGrid(false);
    private void OnCreateGridAndColsClick(object sender, RoutedEventArgs e) => CreateGrid(true);

    private void CreateGrid(bool withCols)
    {
        double cb = double.TryParse(TxtColB.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var b) ? b : 220;
        double ch = double.TryParse(TxtColH.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var h) ? h : 350;
        RunCadAction(() => KtsCadActions.CreateGridAndColumnsInteractive(TxtGridX.Text, TxtGridY.Text, cb, ch, withCols));
    }

    private void OnStairInputChanged(object sender, TextChangedEventArgs e) => UpdateStairCalc();

    private void UpdateStairCalc()
    {
        if (TxtStairCalc is null) return;
        double h = double.TryParse(TxtStairH?.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var hv) ? hv : 3600;
        int n = int.TryParse(TxtStairN?.Text, out var nv) && nv > 0 ? nv : 21;
        double riser = h / n;
        double tread = Math.Round(620.0 - 2.0 * riser);
        string status = (riser >= 150 && riser <= 185 && tread >= 240 && tread <= 300) ? "Đạt chuẩn" : "Cần chỉnh bậc";
        TxtStairCalc.Text = $"h = {riser:0.1} mm · b = {tread:0} mm · 2h+b = {2 * riser + tread:0} ({status})";
    }

    private void OnDrawStairUClick(object sender, RoutedEventArgs e) => DrawStair("U");
    private void OnDrawStairIClick(object sender, RoutedEventArgs e) => DrawStair("I");

    private void DrawStair(string shape)
    {
        double h = double.TryParse(TxtStairH.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var hv) ? hv : 3600;
        int n = int.TryParse(TxtStairN.Text, out var nv) ? nv : 21;
        double w = double.TryParse(TxtStairW.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var wv) ? wv : 1000;
        RunCadAction(() => KtsCadActions.DrawStairPlanInteractive(h, n, w, shape));
    }

    private void OnDrawVoidClick(object sender, RoutedEventArgs e) => RunCadAction(() => KtsCadActions.DrawVoidOrShaftInteractive(false));
    private void OnDrawShaftClick(object sender, RoutedEventArgs e) => RunCadAction(() => KtsCadActions.DrawVoidOrShaftInteractive(true));
    private void OnTagRoomClick(object sender, RoutedEventArgs e) => RunCadAction(() => KtsCadActions.TagRoomAndAreaInteractive(TxtRoomName.Text, TxtRoomFfl.Text));
    private void OnAutoNumberClick(object sender, RoutedEventArgs e) => RunCadAction(() => KtsCadActions.AutoNumberInteractive(TxtAutoNum.Text));

    // --- TAB 3: LAYERS ---
    private void PopulateLayerList()
    {
        if (LstStandardLayers is null) return;
        LstStandardLayers.ItemsSource = KtsBimStandards.Layers.Select(l => new StandardLayerRow
        {
            Name = l.Name,
            DescriptionVi = l.DescriptionVi,
            ColorHex = KtsBimStandards.AciToHex(l.ColorIndex),
            LineweightDisplay = _useA3Profile ? l.LineweightA3Text : l.LineweightA0Text
        }).ToList();
    }

    private void RefreshLayerHealth()
    {
        try
        {
            var h = KtsCadActions.GetLayerHealth();
            TxtStdLayCount.Text = $"{h.StandardPresent}/58";
            TxtStrayLayCount.Text = h.StrayCount.ToString();
        }
        catch { /* ignore when no active doc */ }
    }

    private void OnLoad58LayersWithSwatchClick(object sender, RoutedEventArgs e)
    {
        RunCadAction(() => KtsCadActions.Ensure58Layers(_useA3Profile, true));
        RefreshLayerHealth();
    }

    private void OnLoad58LayersOnlyClick(object sender, RoutedEventArgs e)
    {
        RunCadAction(() => KtsCadActions.Ensure58Layers(_useA3Profile, false));
        RefreshLayerHealth();
    }

    private void OnRefreshLayersClick(object sender, RoutedEventArgs e)
    {
        RefreshLayerHealth();
        SetStatus("Đã cập nhật thống kê Layer bản vẽ hiện tại.");
    }

    // --- TAB 4: QA & AUDIT ---
    private void OnRunQuickAuditClick(object sender, RoutedEventArgs e)
    {
        try
        {
            var issues = KtsCadActions.QuickAuditActiveDrawing();
            LstAuditIssues.ItemsSource = issues;
            SetStatus(issues.Count == 0
                ? "Quét xong: 0 lỗi chồng thiết bị, 0 đối tượng trên layer rác!"
                : $"Phát hiện {issues.Count} điểm cần kiểm tra — Click từng dòng để ZOOM tới lỗi.");
        }
        catch (Exception ex)
        {
            SetStatus($"Lỗi quét: {ex.Message}");
        }
    }

    private void OnAuditIssueSelected(object sender, SelectionChangedEventArgs e)
    {
        if (LstAuditIssues.SelectedItem is QuickAuditIssue iss)
        {
            try
            {
                KtsCadActions.ZoomToPoint(iss.FocusX, iss.FocusY, iss.FocusRadius);
                SetStatus($"Đã ZOOM tới {iss.Handle}: {iss.Code}");
            }
            catch (Exception ex)
            {
                SetStatus($"Lỗi Zoom: {ex.Message}");
            }
        }
    }

    private void OnOpenLibraryFolderClick(object sender, RoutedEventArgs e)
    {
        if (Directory.Exists(_settings.LibraryRoot))
            Process.Start(new ProcessStartInfo { FileName = _settings.LibraryRoot, UseShellExecute = true });
        else
            SetStatus("Thư mục thư viện chưa tồn tại — hãy chọn ở Tab AI & Cài đặt.");
    }

    // --- TAB 5: AI & SETTINGS ---
    private void RefreshMcpStatus()
    {
        var r = _routerProvider();
        if (r is null)
            TxtMcpStatus.Text = "Bridge chưa khởi tạo.";
        else
            TxtMcpStatus.Text = $"Pipe: {r.PipeName}\nChế độ: {r.PermissionModeString} · v{ProtocolJson.BridgeVersion}";
    }

    private void OnSetReadOnlyClick(object sender, RoutedEventArgs e)
    {
        var r = _routerProvider();
        if (r is not null) r.IsReadOnly = true;
        RefreshMcpStatus();
        SetStatus("Đã khóa MCP ở chế độ CHỈ ĐỌC (Read-Only).");
    }

    private void OnSetReadWriteClick(object sender, RoutedEventArgs e)
    {
        var r = _routerProvider();
        if (r is not null) r.IsReadOnly = false;
        RefreshMcpStatus();
        SetStatus("Đã mở MCP ở chế độ ĐỌC + GHI (Có Rollback).");
    }

    private void OnUndoClick(object sender, RoutedEventArgs e)
    {
        KtsCadActions.SendUndoCommand();
        SetStatus("Đã gửi lệnh hoàn tác (UNDO 1) tới AutoCAD.");
    }

    private void OnBrowseLibraryClick(object sender, RoutedEventArgs e)
    {
        using var dlg = new WinForms.FolderBrowserDialog
        {
            Description = "Chọn thư mục Kho Thư viện KTS BIM (chứa library_manifest.json)",
            SelectedPath = Directory.Exists(_settings.LibraryRoot) ? _settings.LibraryRoot : string.Empty
        };
        if (dlg.ShowDialog() == WinForms.DialogResult.OK)
        {
            _settings.LibraryRoot = dlg.SelectedPath;
            _settings.Save();
            TxtLibraryRoot.Text = _settings.LibraryRoot;
            LoadLibraryManifest();
        }
    }

    private void OnReloadManifestClick(object sender, RoutedEventArgs e)
    {
        _settings.LibraryRoot = TxtLibraryRoot.Text.Trim();
        _settings.Save();
        LoadLibraryManifest();
    }

    private void OnInstallLibraryZipClick(object sender, RoutedEventArgs e)
    {
        using var dlg = new WinForms.OpenFileDialog
        {
            Title = "Chọn gói KTS_BIM_Library_v2.0.zip để giải nén vào Kho Thư viện",
            Filter = "KTS Library Zip (*.zip)|*.zip"
        };
        if (dlg.ShowDialog() == WinForms.DialogResult.OK)
        {
            try
            {
                var target = string.IsNullOrWhiteSpace(TxtLibraryRoot.Text)
                    ? KtsPluginSettings.DefaultLibraryRoot
                    : TxtLibraryRoot.Text.Trim();
                int n = KtsPluginSettings.InstallLibraryZip(dlg.FileName, target);
                _settings.LibraryRoot = target;
                _settings.Save();
                TxtLibraryRoot.Text = target;
                LoadLibraryManifest();
                SetStatus($"Đã giải nén {n} file thư viện vào {target}.");
            }
            catch (Exception ex)
            {
                SetStatus($"Lỗi giải nén .zip: {ex.Message}");
            }
        }
    }
}
