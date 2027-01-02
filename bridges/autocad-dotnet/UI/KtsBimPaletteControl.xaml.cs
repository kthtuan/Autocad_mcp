using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using AcadApp = Autodesk.AutoCAD.ApplicationServices.Application;
using MediaBrushes = System.Windows.Media.Brushes;
using MediaColor = System.Windows.Media.Color;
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
    private string _paperProfile = "A0_A1";
    private double _lwScale = 1.0;
    private bool _isCollapsed;

    public event Action<bool>? CollapseToggled;

    public KtsBimPaletteControl(Func<DocumentRouter?> routerProvider)
    {
        InitializeComponent();
        _routerProvider = routerProvider;
        _settings = KtsPluginSettings.Load();
        _paperProfile = NormalizePaperProfile(_settings.PlotProfile);
        _lwScale = Math.Clamp(_settings.LineweightScale <= 0 ? 1.0 : _settings.LineweightScale, 0.5, 2.0);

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
        TxtLwScale.Text = _lwScale.ToString("0.0", CultureInfo.InvariantCulture);

        UpdatePlotButtons();
        UpdateStairCalc();
        AssignRailIcons();
        LoadLibraryManifest();
        if (CmbDoorBlockSource.Items.Count == 0) PopulateDoorBlockSources();
        UpdateDoorPreview();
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

    private void SetStatus(string msg)
    {
        if (Dispatcher.CheckAccess()) TxtStatus.Text = msg;
        else Dispatcher.BeginInvoke(() => TxtStatus.Text = msg);
    }

    /// <summary>
    /// Runs an interactive AutoCAD command cleanly in AutoCAD's native Modal Command Context
    /// via _KTSRUNPENDING (zero WPF focus fights, zero OLE deadlocks, full OSNAP/ORTHO/Jig/Undo).
    /// </summary>
    private void RunCadInteractive(Func<string> action, bool preservePickSet = false)
    {
        SetStatus("Đang chuyển lệnh sang AutoCAD (nhấn Esc trên CAD để hủy)...");
        KtsPaletteHost.DispatchCadAction(action, SetStatus, preservePickSet);
    }

    /// <summary>
    /// Runs a fast non-interactive database operation (e.g., layer table update).
    /// </summary>
    private void RunCadAction(Func<string> action)
    {
        try
        {
            var result = action();
            SetStatus(result);
        }
        catch (Exception ex)
        {
            SetStatus($"Lỗi: {ex.Message}");
        }
    }

    // --- PLOT PROFILE & PAPER-SIZE LINEWEIGHTS ---
    private static string NormalizePaperProfile(string? raw) => (raw ?? "A0_A1").ToUpperInvariant() switch
    {
        "A4" => "A4",
        "A3" or "A3_A4" => "A3",
        "A2" => "A2",
        _ => "A0_A1"
    };

    private bool IsSmallPaperProfile => _paperProfile is "A3" or "A4";

    private void UpdatePlotButtons()
    {
        var activeBg = new SolidColorBrush(MediaColor.FromRgb(59, 130, 246));
        var idleBg = new SolidColorBrush(MediaColor.FromRgb(29, 33, 40));
        var idleFg = new SolidColorBrush(MediaColor.FromRgb(147, 157, 174));

        BtnPlotA0.Background = !IsSmallPaperProfile ? activeBg : idleBg;
        BtnPlotA0.Foreground = !IsSmallPaperProfile ? MediaBrushes.White : idleFg;
        BtnPlotA3.Background = IsSmallPaperProfile ? activeBg : idleBg;
        BtnPlotA3.Foreground = IsSmallPaperProfile ? MediaBrushes.White : idleFg;

        void StylePaper(System.Windows.Controls.Button? btn, bool on)
        {
            if (btn is null) return;
            btn.Background = on ? activeBg : idleBg;
            btn.Foreground = on ? MediaBrushes.White : idleFg;
        }
        StylePaper(BtnPaperA0, _paperProfile == "A0_A1");
        StylePaper(BtnPaperA2, _paperProfile == "A2");
        StylePaper(BtnPaperA3, _paperProfile == "A3");
        StylePaper(BtnPaperA4, _paperProfile == "A4");

        TxtPlotModeStat.Text = _paperProfile switch
        {
            "A4" => "A4",
            "A3" => "A3",
            "A2" => "A2",
            _ => "A0–A1"
        };
        PopulateLayerList();
    }

    private void ApplyCurrentPaperProfile(bool? lwtOverride = null)
    {
        if (TxtLwScale is not null &&
            double.TryParse(TxtLwScale.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out double sc))
        {
            _lwScale = Math.Clamp(sc, 0.5, 2.0);
        }
        _settings.PlotProfile = _paperProfile;
        _settings.LineweightScale = _lwScale;
        _settings.Save();
        UpdatePlotButtons();
        RunCadAction(() => KtsCadActions.ApplyPlotPaperProfile(_paperProfile, _lwScale, lwtOverride));
        RefreshLayerHealth();
    }

    private void OnPlotA0Click(object sender, RoutedEventArgs e)
    {
        _paperProfile = "A0_A1";
        ApplyCurrentPaperProfile();
    }

    private void OnPlotA3Click(object sender, RoutedEventArgs e)
    {
        _paperProfile = "A3";
        ApplyCurrentPaperProfile();
    }

    private void OnSelectPaperProfileClick(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button { Tag: string tag })
        {
            _paperProfile = NormalizePaperProfile(tag);
            ApplyCurrentPaperProfile();
        }
    }

    private void OnLwScaleMinus(object sender, RoutedEventArgs e)
    {
        _lwScale = Math.Round(Math.Clamp(_lwScale - 0.1, 0.5, 2.0), 1);
        TxtLwScale.Text = _lwScale.ToString("0.0", CultureInfo.InvariantCulture);
        UpdatePlotButtons();
    }

    private void OnLwScalePlus(object sender, RoutedEventArgs e)
    {
        _lwScale = Math.Round(Math.Clamp(_lwScale + 0.1, 0.5, 2.0), 1);
        TxtLwScale.Text = _lwScale.ToString("0.0", CultureInfo.InvariantCulture);
        UpdatePlotButtons();
    }

    private void OnToggleLwt(object sender, RoutedEventArgs e)
    {
        if (_settings is null) return;
        bool on = ChkShowLwt.IsChecked == true;
        try { AcadApp.SetSystemVariable("LWDISPLAY", on ? 1 : 0); } catch { /* ignore */ }
        SetStatus(on ? "Đã bật hiển thị độ dày nét (LWDISPLAY = ON)." : "Đã tắt hiển thị độ dày nét (LWDISPLAY = OFF).");
    }

    private void OnApplyPaperLineweightsClick(object sender, RoutedEventArgs e) =>
        ApplyCurrentPaperProfile(ChkShowLwt?.IsChecked);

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
            PopulateDoorBlockSources();
            SetStatus($"Đã nạp {_allBlocks.Count} block từ {Path.GetFileName(_settings.LibraryRoot)}.");
        }
        catch (Exception ex)
        {
            TxtLibCount.Text = "Lỗi manifest";
            SetStatus($"Lỗi đọc manifest: {ex.Message}");
        }
    }

    private static readonly Regex JunkNameRegex = new(
        @"^(A\$C|_|[0-9]+$|[0-9]{4,}[a-z]{3,}|[a-z]{5,}[0-9]{2,}$|.*(tick|arrow|oblique|dot|blank|integral|origin))",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    private static bool IsJunkBlock(BlockListViewItem b)
    {
        if (b.EntityCount <= 0) return true;
        string n = (b.Name ?? string.Empty).Trim();
        if (n.Length <= 1) return true;
        if (n.StartsWith("A$C", StringComparison.OrdinalIgnoreCase)) return true;
        if (n.StartsWith("_", StringComparison.Ordinal)) return true;
        if (n.StartsWith("*", StringComparison.Ordinal)) return true;
        if (n.All(char.IsDigit)) return true;
        if (JunkNameRegex.IsMatch(n) && !b.IsDynamic) return true;
        return false;
    }

    private void FilterBlocks()
    {
        if (TxtLibSearch is null || ChkDynamicOnly is null || LstBlocks is null || TxtLibCount is null) return;
        var q = (TxtLibSearch.Text ?? string.Empty).Trim();
        bool dynOnly = ChkDynamicOnly.IsChecked == true;
        bool hideJunk = ChkHideJunk is null || ChkHideJunk.IsChecked == true;

        var allMatched = _allBlocks.Where(b =>
            (_selectedCategory == "all" || b.CategoryId == _selectedCategory) &&
            (!dynOnly || b.IsDynamic) &&
            (!hideJunk || !IsJunkBlock(b)) &&
            (string.IsNullOrEmpty(q) ||
             b.Name.Contains(q, StringComparison.OrdinalIgnoreCase) ||
             b.CategoryShort.Contains(q, StringComparison.OrdinalIgnoreCase) ||
             b.DefaultLayer.Contains(q, StringComparison.OrdinalIgnoreCase)))
            .OrderByDescending(b => b.IsDynamic)
            .ThenByDescending(b => b.HasAttributes)
            .ThenBy(b => b.Name, StringComparer.OrdinalIgnoreCase)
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

    private void OnBlockCardClick(object sender, MouseButtonEventArgs e)
    {
        var item = FindAncestorBlockItem(e.OriginalSource as DependencyObject);
        if (item is null) return;
        LstBlocks.SelectedItem = item;
        if (ChkOneClickInsert?.IsChecked == true)
        {
            TriggerInsertForItem(item);
        }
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
        TriggerInsertForItem(item);
    }

    private void PopulateDoorBlockSources()
    {
        if (CmbDoorBlockSource is null) return;
        CmbDoorBlockSource.Items.Clear();
        CmbDoorBlockSource.Items.Add(new ComboBoxItem
        {
            Content = "Block chuẩn KTS (tự đóng Block · không vỡ nét)",
            Tag = null
        });

        var doorBlocks = _allBlocks
            .Where(b => (b.CategoryId == "02" ||
                         b.DefaultLayer.Equals("A-DOOR", StringComparison.OrdinalIgnoreCase) ||
                         b.DefaultLayer.Equals("A-GLAZ", StringComparison.OrdinalIgnoreCase)) &&
                        !IsJunkBlock(b))
            .OrderByDescending(b => b.IsDynamic)
            .ThenBy(b => b.Name, StringComparer.OrdinalIgnoreCase)
            .Take(80);

        foreach (var blk in doorBlocks)
        {
            string badge = blk.IsDynamic ? "⚡ DYN · " : "";
            CmbDoorBlockSource.Items.Add(new ComboBoxItem
            {
                Content = $"{badge}{blk.Name}",
                Tag = blk
            });
        }
        CmbDoorBlockSource.SelectedIndex = 0;
        UpdateDoorPreview();
    }

    private void OnDoorPreviewSelectionChanged(object sender, SelectionChangedEventArgs e) => UpdateDoorPreview();
    private void OnDoorPreviewTextChanged(object sender, TextChangedEventArgs e) => UpdateDoorPreview();

    private void UpdateDoorPreview()
    {
        if (ImgDoorPreview is null || TxtDoorPreviewCaption is null || _settings is null) return;
        try
        {
            var libDoor = (CmbDoorBlockSource?.SelectedItem as ComboBoxItem)?.Tag as BlockListViewItem;
            if (libDoor is not null)
            {
                var thumb = libDoor.Thumbnail ?? KtsBlockThumbnailService.TryGetCachedThumbnail(libDoor.DwgPath, libDoor.Name);
                if (thumb is null && File.Exists(libDoor.DwgPath))
                {
                    KtsBlockThumbnailService.RenderBatchForDwg(libDoor.DwgPath, new[] { libDoor });
                    thumb = libDoor.Thumbnail;
                }
                ImgDoorPreview.Source = thumb;
                TxtDoorPreviewCaption.Text = libDoor.IsDynamic ? $"⚡ {libDoor.Name}" : libDoor.Name;
                return;
            }

            string kind = (CmbOpenKind?.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "door";
            string sw = (CmbOpenSwing?.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "L_S";
            bool swingLeft = sw.StartsWith("L");
            bool hingeStart = sw.EndsWith("S");
            double w = double.TryParse(TxtOpenW?.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var wv) && wv > 0 ? wv : 900.0;
            string mark = TxtOpenMark?.Text ?? string.Empty;

            ImgDoorPreview.Source = KtsBlockThumbnailService.RenderStandardOpeningPreview(kind, swingLeft, hingeStart, w, mark);
            TxtDoorPreviewCaption.Text = kind switch
            {
                "sliding_door" => "KTS · Cửa lùa",
                "window" => "KTS · Cửa sổ",
                "cased_opening" => "KTS · Ô mở",
                _ => "KTS · Cửa quay"
            };
        }
        catch { /* non-fatal preview render error */ }
    }

    private void TriggerInsertForItem(BlockListViewItem item)
    {
        double scale = double.TryParse(TxtInsertScale.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var s) && s > 0 ? s : item.SuggestedScale;
        double rot = double.TryParse(TxtInsertRot.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var r) ? r : 0.0;
        bool pickRot = ChkPickRot.IsChecked == true;
        bool repeat = ChkRepeatInsert?.IsChecked == true;
        bool explode = ChkExplodeInsert?.IsChecked == true;
        bool isOpeningBlock = item.CategoryId == "02"
            || item.DefaultLayer.Equals("A-DOOR", StringComparison.OrdinalIgnoreCase)
            || item.DefaultLayer.Equals("A-GLAZ", StringComparison.OrdinalIgnoreCase);
        bool autoCut = ChkAutoCutWall?.IsChecked == true && isOpeningBlock && !explode;
        RunCadInteractive(() => KtsCadActions.InsertLibraryBlockInteractive(
            item.DwgPath, item.Name, item.DefaultLayer, scale, rot, pickRot, repeat, explode, autoCut));
    }

    private void OnOpenAcadBlocksPaletteClick(object sender, RoutedEventArgs e)
    {
        var doc = AcadApp.DocumentManager.MdiActiveDocument;
        doc?.SendStringToExecute("_BLOCKSPALETTE ", true, false, false);
        SetStatus("Đã mở bảng Blocks Palette gốc của AutoCAD.");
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
        string hatchPat = (CmbWallHatchPattern?.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? "ANSI31";
        double hatchScale = double.TryParse(TxtWallHatchScale?.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var hs) && hs > 0 ? hs : 100.0;
        _settings.DefaultWallThicknessMm = thk;
        _settings.Save();
        RunCadInteractive(() => KtsCadActions.DrawWallChainInteractive(thk, align, layer, closed, hatch, wrapAsBlock, hatchPat, hatchScale));
    }

    private void OnBlockSelectedClick(object sender, RoutedEventArgs e)
    {
        RunCadInteractive(KtsCadActions.BlockSelectedEntitiesInteractive, preservePickSet: true);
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
        var libDoor = (CmbDoorBlockSource?.SelectedItem as ComboBoxItem)?.Tag as BlockListViewItem;
        string? libDwg = libDoor?.DwgPath;
        string? libBlk = libDoor?.Name;
        _settings.DefaultOpeningWidthMm = w;
        _settings.Save();
        RunCadInteractive(() => KtsCadActions.PlaceOpeningInWallInteractive(w, kind, swingLeft, hingeStart, mark, libDwg, libBlk));
    }

    private void OnCreateGridOnlyClick(object sender, RoutedEventArgs e) => CreateGrid(false);
    private void OnCreateGridAndColsClick(object sender, RoutedEventArgs e) => CreateGrid(true);

    private void CreateGrid(bool withCols)
    {
        double cb = double.TryParse(TxtColB.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var b) ? b : 220;
        double ch = double.TryParse(TxtColH.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out var h) ? h : 350;
        string gx = TxtGridX.Text;
        string gy = TxtGridY.Text;
        RunCadInteractive(() => KtsCadActions.CreateGridAndColumnsInteractive(gx, gy, cb, ch, withCols));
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
        RunCadInteractive(() => KtsCadActions.DrawStairPlanInteractive(h, n, w, shape));
    }

    private void OnDrawVoidClick(object sender, RoutedEventArgs e) => RunCadInteractive(() => KtsCadActions.DrawVoidOrShaftInteractive(false));
    private void OnDrawShaftClick(object sender, RoutedEventArgs e) => RunCadInteractive(() => KtsCadActions.DrawVoidOrShaftInteractive(true));
    private void OnTagRoomClick(object sender, RoutedEventArgs e)
    {
        string rName = TxtRoomName.Text;
        string rFfl = TxtRoomFfl.Text;
        RunCadInteractive(() => KtsCadActions.TagRoomAndAreaInteractive(rName, rFfl));
    }
    private void OnAutoNumberClick(object sender, RoutedEventArgs e)
    {
        string seed = TxtAutoNum.Text;
        RunCadInteractive(() => KtsCadActions.AutoNumberInteractive(seed));
    }

    // --- TAB 3: LAYERS ---
    private void PopulateLayerList()
    {
        if (LstStandardLayers is null) return;
        LstStandardLayers.ItemsSource = KtsBimStandards.Layers.Select(l => new StandardLayerRow
        {
            Name = l.Name,
            DescriptionVi = l.DescriptionVi,
            ColorHex = KtsBimStandards.AciToHex(l.ColorIndex),
            LineweightDisplay = KtsBimStandards.FormatLineweightDisplay(l, _paperProfile, _lwScale)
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
        string prof = _paperProfile;
        double sc = _lwScale;
        bool isA3 = IsSmallPaperProfile;
        RunCadInteractive(() =>
        {
            string msg = KtsCadActions.Ensure58Layers(isA3, true, prof, sc);
            Dispatcher.BeginInvoke(RefreshLayerHealth);
            return msg;
        });
    }

    private void OnLoad58LayersOnlyClick(object sender, RoutedEventArgs e)
    {
        RunCadAction(() => KtsCadActions.Ensure58Layers(IsSmallPaperProfile, false, _paperProfile, _lwScale));
        RefreshLayerHealth();
    }

    private void OnNormalizeLegacyLayersClick(object sender, RoutedEventArgs e)
    {
        RunCadAction(() => KtsCadActions.NormalizeLegacyLayers(_paperProfile, _lwScale, purgeEmptyOldLayers: true));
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

    private async void OnDownloadLibraryGitHubClick(object sender, RoutedEventArgs e)
    {
        BtnDownloadLibOnline.IsEnabled = false;
        try
        {
            var target = string.IsNullOrWhiteSpace(TxtLibraryRoot.Text)
                ? KtsPluginSettings.DefaultLibraryRoot
                : TxtLibraryRoot.Text.Trim();
            string repo = string.IsNullOrWhiteSpace(_settings.LibraryReleaseRepo)
                ? "kthtuan/Autocad_mcp"
                : _settings.LibraryReleaseRepo;

            var (ok, msg) = await KtsPluginSettings.DownloadLatestLibraryFromGitHubAsync(target, repo, SetStatus);
            if (ok)
            {
                _settings.LibraryRoot = target;
                _settings.Save();
                TxtLibraryRoot.Text = target;
                LoadLibraryManifest();
            }
            SetStatus(msg);
        }
        catch (Exception ex)
        {
            SetStatus($"Lỗi tải thư viện online: {ex.Message}");
        }
        finally
        {
            BtnDownloadLibOnline.IsEnabled = true;
        }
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
