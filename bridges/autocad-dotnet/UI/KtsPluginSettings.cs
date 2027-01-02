using System.ComponentModel;
using System.IO;
using System.IO.Compression;
using System.Net.Http;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Windows.Media;

namespace KtsData.AutoCadMcp.Bridge.UI;

public sealed class KtsPluginSettings
{
    public string LibraryRoot { get; set; } = string.Empty;
    public string PlotProfile { get; set; } = "A0_A1";
    public double LineweightScale { get; set; } = 1.0;
    public string LibraryReleaseRepo { get; set; } = "kthtuan/Autocad_mcp";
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

    /// <summary>
    /// Checks GitHub Releases for the latest KTS_BIM_Library_*.zip asset, downloads it,
    /// and installs it directly into targetDir so users get 1-click library updates after release.
    /// </summary>
    public static async Task<(bool Ok, string Message)> DownloadLatestLibraryFromGitHubAsync(
        string targetDir,
        string repoSlug = "kthtuan/Autocad_mcp",
        Action<string>? onProgress = null)
    {
        using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(120) };
        http.DefaultRequestHeaders.UserAgent.ParseAdd("KtsAutoCadMcp-Plugin/0.4");
        http.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");

        string apiUrl = $"https://api.github.com/repos/{repoSlug}/releases/latest";
        onProgress?.Invoke($"Đang kiểm tra bản phát hành mới trên GitHub ({repoSlug})...");

        using var resp = await http.GetAsync(apiUrl);
        if (resp.StatusCode == System.Net.HttpStatusCode.NotFound)
        {
            return (false, "Chưa có GitHub Release chính thức (các PR v0.4 đang ở trạng thái Draft). Hãy dùng nút cài từ file .zip cục bộ.");
        }
        if (!resp.IsSuccessStatusCode)
        {
            return (false, $"GitHub phản hồi lỗi HTTP {(int)resp.StatusCode}. Bạn có thể cài từ file .zip cục bộ.");
        }

        string json = await resp.Content.ReadAsStringAsync();
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        string tag = root.TryGetProperty("tag_name", out var tProp) ? (tProp.GetString() ?? "latest") : "latest";

        string? downloadUrl = null;
        string? assetName = null;
        if (root.TryGetProperty("assets", out var assets) && assets.ValueKind == JsonValueKind.Array)
        {
            foreach (var a in assets.EnumerateArray())
            {
                string name = a.TryGetProperty("name", out var nProp) ? (nProp.GetString() ?? string.Empty) : string.Empty;
                if (name.StartsWith("KTS_BIM_Library", StringComparison.OrdinalIgnoreCase) &&
                    name.EndsWith(".zip", StringComparison.OrdinalIgnoreCase))
                {
                    assetName = name;
                    downloadUrl = a.TryGetProperty("browser_download_url", out var uProp) ? uProp.GetString() : null;
                    break;
                }
            }
        }

        if (string.IsNullOrWhiteSpace(downloadUrl) || string.IsNullOrWhiteSpace(assetName))
        {
            return (false, $"Release {tag} chưa đính kèm gói KTS_BIM_Library_*.zip. Hãy dùng nút cài thủ công từ .zip.");
        }

        string tempZip = Path.Combine(Path.GetTempPath(), $"kts_lib_{Guid.NewGuid():N}.zip");
        try
        {
            onProgress?.Invoke($"Đang tải {assetName} ({tag})...");
            using (var zipResp = await http.GetAsync(downloadUrl, HttpCompletionOption.ResponseHeadersRead))
            {
                zipResp.EnsureSuccessStatusCode();
                await using var netStream = await zipResp.Content.ReadAsStreamAsync();
                await using var fileStream = File.Create(tempZip);
                await netStream.CopyToAsync(fileStream);
            }

            onProgress?.Invoke($"Đang giải nén {assetName} vào Kho Thư viện...");
            int extracted = InstallLibraryZip(tempZip, targetDir);
            File.WriteAllText(
                Path.Combine(targetDir, "library_version.json"),
                JsonSerializer.Serialize(new { tag, asset = assetName, repo = repoSlug, updated_utc = DateTime.UtcNow.ToString("o") },
                    new JsonSerializerOptions { WriteIndented = true }));

            return (true, $"Đã tự động cập nhật Thư viện {tag} ({assetName} · {extracted} file) từ GitHub Releases.");
        }
        finally
        {
            try { if (File.Exists(tempZip)) File.Delete(tempZip); } catch { /* ignore */ }
        }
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
