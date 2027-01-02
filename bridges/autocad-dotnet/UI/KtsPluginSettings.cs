using System.ComponentModel;
using System.IO;
using System.IO.Compression;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Windows.Media;

namespace KtsData.AutoCadMcp.Bridge.UI;

public sealed class KtsPluginSettings
{
    public string LibraryRoot { get; set; } = string.Empty;
    public string PlotProfile { get; set; } = "A0_A1_A2";
    public double DefaultWallThicknessMm { get; set; } = 220.0;
    public double DefaultOpeningWidthMm { get; set; } = 900.0;
    public double DefaultStairHeightMm { get; set; } = 3600.0;
    public int DefaultStairSteps { get; set; } = 21;

    private static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "KTS-Data", "AutoCAD-MCP", "kts-plugin-settings.json");

    public static string DefaultLibraryRoot => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "KTS-Data", "AutoCAD-MCP", "library");

    public static KtsPluginSettings Load()
    {
        try
        {
            if (File.Exists(SettingsPath))
            {
                var s = JsonSerializer.Deserialize<KtsPluginSettings>(File.ReadAllText(SettingsPath));
                if (s is not null)
                {
                    s.EnsureValidLibraryRoot();
                    return s;
                }
            }
        }
        catch { /* fall back to defaults */ }

        var def = new KtsPluginSettings();
        def.EnsureValidLibraryRoot();
        return def;
    }

    public void Save()
    {
        try
        {
            var dir = Path.GetDirectoryName(SettingsPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            File.WriteAllText(SettingsPath, JsonSerializer.Serialize(this, new JsonSerializerOptions { WriteIndented = true }));
        }
        catch { /* ignore persistence failure */ }
    }

    public void EnsureValidLibraryRoot()
    {
        if (!string.IsNullOrWhiteSpace(LibraryRoot) && Directory.Exists(LibraryRoot))
            return;

        // 1. Default installed library directory under %LOCALAPPDATA%\KTS-Data\AutoCAD-MCP\library
        if (Directory.Exists(DefaultLibraryRoot) && File.Exists(Path.Combine(DefaultLibraryRoot, "library_manifest.json")))
        {
            LibraryRoot = DefaultLibraryRoot;
            return;
        }

        // 2. Environment variable override (useful for studio LAN/NAS deployments)
        var envLib = Environment.GetEnvironmentVariable("KTS_AUTOCAD_LIBRARY_DIR");
        if (!string.IsNullOrWhiteSpace(envLib) && Directory.Exists(envLib))
        {
            LibraryRoot = envLib;
            return;
        }

        LibraryRoot = DefaultLibraryRoot;
    }

    /// <summary>
    /// Extracts a KTS_BIM_Library_v2.0.zip package into the target library directory safely.
    /// </summary>
    public static int InstallLibraryZip(string zipPath, string targetDir)
    {
        if (!File.Exists(zipPath))
            throw new FileNotFoundException("Không tìm thấy gói thư viện .zip.", zipPath);

        Directory.CreateDirectory(targetDir);
        int count = 0;
        using var archive = ZipFile.OpenRead(zipPath);
        foreach (var entry in archive.Entries)
        {
            if (string.IsNullOrEmpty(entry.Name)) continue;
            var fullDest = Path.GetFullPath(Path.Combine(targetDir, entry.FullName));
            var fullRoot = Path.GetFullPath(targetDir);
            if (!fullDest.StartsWith(fullRoot, StringComparison.OrdinalIgnoreCase)) continue;
            var parent = Path.GetDirectoryName(fullDest);
            if (!string.IsNullOrEmpty(parent)) Directory.CreateDirectory(parent);
            entry.ExtractToFile(fullDest, overwrite: true);
            count++;
        }
        return count;
    }
}

public sealed class LibraryManifestModel
{
    [JsonPropertyName("manifest_version")]
    public string ManifestVersion { get; set; } = "1.0.0";

    [JsonPropertyName("layer_standard")]
    public string LayerStandard { get; set; } = "KTS-BIM-ISO13567 (58 layers)";

    [JsonPropertyName("categories")]
    public List<LibraryCategoryModel> Categories { get; set; } = new();
}

public sealed class LibraryCategoryModel
{
    [JsonPropertyName("category_id")]
    public string CategoryId { get; set; } = string.Empty;

    [JsonPropertyName("title_vi")]
    public string TitleVi { get; set; } = string.Empty;

    [JsonPropertyName("dwg_file")]
    public string DwgFile { get; set; } = string.Empty;

    [JsonPropertyName("default_layer")]
    public string DefaultLayer { get; set; } = "A-DETL-MEDM";

    [JsonPropertyName("suggested_scale_to_mm")]
    public double SuggestedScaleToMm { get; set; } = 1.0;

    [JsonPropertyName("blocks")]
    public List<LibraryBlockEntry> Blocks { get; set; } = new();
}

public sealed class LibraryBlockEntry
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("is_dynamic")]
    public bool IsDynamic { get; set; }

    [JsonPropertyName("attribute_tags")]
    public List<string> AttributeTags { get; set; } = new();

    [JsonPropertyName("entity_count")]
    public int EntityCount { get; set; }
}

public sealed class BlockListViewItem : INotifyPropertyChanged
{
    private ImageSource? _thumbnail;

    public string Name { get; set; } = string.Empty;
    public string CategoryId { get; set; } = string.Empty;
    public string CategoryShort { get; set; } = string.Empty;
    public string DwgPath { get; set; } = string.Empty;
    public string DefaultLayer { get; set; } = "A-DETL-MEDM";
    public bool IsDynamic { get; set; }
    public bool HasAttributes { get; set; }
    public int EntityCount { get; set; }
    public double SuggestedScale { get; set; } = 1.0;

    public ImageSource? Thumbnail
    {
        get => _thumbnail;
        set
        {
            if (ReferenceEquals(_thumbnail, value)) return;
            _thumbnail = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(Thumbnail)));
        }
    }

    public string BadgeText => IsDynamic ? "⚡ DYN" : HasAttributes ? "ATT" : "BLK";
    public string BadgeColorHex => IsDynamic ? "#FBBF24" : HasAttributes ? "#A78BFA" : "#94A3B8";

    public event PropertyChangedEventHandler? PropertyChanged;
}
