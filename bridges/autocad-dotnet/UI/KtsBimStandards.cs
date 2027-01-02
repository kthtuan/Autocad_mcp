using Autodesk.AutoCAD.Colors;
using Autodesk.AutoCAD.DatabaseServices;
using AcadColor = Autodesk.AutoCAD.Colors.Color;

namespace KtsData.AutoCadMcp.Bridge.UI;

public sealed record KtsLayerSpec(
    string Group,
    string Name,
    short ColorIndex,
    string Linetype,
    int LineweightA0,
    int LineweightA3,
    bool Plottable,
    string DescriptionVi)
{
    public string LineweightA0Text => Plottable ? $"{LineweightA0 / 100.0:0.00}" : "NoPlot";
    public string LineweightA3Text => Plottable ? $"{LineweightA3 / 100.0:0.00}" : "NoPlot";
}

/// <summary>
/// Canonical 58-layer KTS BIM / ISO 13567 / AIA / Revit architectural standard with A0-A2 and A3-A4 plot profiles.
/// Synchronized 1:1 with standards/kts-bim-iso13567-layers.json.
/// </summary>
public static class KtsBimStandards
{
    public static readonly string[] RequiredLinetypes =
    [
        "CENTER", "CENTER2", "DASHED2", "HIDDEN2",
        "ACAD_ISO03W100", "ACAD_ISO04W100", "ACAD_ISO05W100"
    ];

    public static readonly IReadOnlyList<KtsLayerSpec> Layers =
    [
        // G-General (14)
        new("G-General", "G-GRID",           185, "CENTER",         9,  5,  true,  "Lưới trục kết cấu chính"),
        new("G-General", "G-GRID-SUB",       8,   "CENTER2",        5,  5,  true,  "Lưới trục phụ / tim tường"),
        new("G-General", "G-GRID-IDEN",      30,  "Continuous",     15, 10, true,  "Ký hiệu đầu trục"),
        new("G-General", "G-ANNO-DIMS",      37,  "Continuous",     9,  5,  true,  "Kích thước trục & chính"),
        new("G-General", "G-ANNO-DIMS-INTR", 252, "Continuous",     5,  5,  true,  "Kích thước thông thủy & NT"),
        new("G-General", "G-ANNO-NOTE",      7,   "Continuous",     15, 10, true,  "Ghi chú bản vẽ & chỉ dẫn"),
        new("G-General", "G-ANNO-TITL",      7,   "Continuous",     25, 18, true,  "Tên mặt bằng, mặt đứng, cắt"),
        new("G-General", "G-ANNO-SYMB",      30,  "Continuous",     15, 10, true,  "Ký hiệu mặt cắt, cao độ"),
        new("G-General", "G-ANNO-REVS",      1,   "Continuous",     25, 18, true,  "Đám mây sửa đổi Revision"),
        new("G-General", "G-ANNO-TABL",      7,   "Continuous",     13, 9,  true,  "Bảng thống kê cửa, phòng"),
        new("G-General", "G-ANNO-TBLK-OUTR", 60,  "Continuous",     50, 35, true,  "Khung tên nét bao đậm"),
        new("G-General", "G-ANNO-TBLK-INNR", 8,   "Continuous",     18, 13, true,  "Khung tên nét chia ô"),
        new("G-General", "G-ANNO-TBLK-TEXT", 9,   "Continuous",     13, 9,  true,  "Chữ & thuộc tính khung tên"),
        new("G-General", "G-ANNO-NPLT",      5,   "Continuous",     5,  5,  false, "Đường gióng, Viewport không in"),

        // S-Structure (6)
        new("S-Structure", "S-COLS",           1,   "Continuous",   40, 25, true,  "Cột kết cấu (nét cắt đậm)"),
        new("S-Structure", "S-COLS-PATT",      1,   "Continuous",   5,  5,  true,  "Hatch đặc / bê tông cột"),
        new("S-Structure", "S-WALL-CONC",      1,   "Continuous",   40, 25, true,  "Vách bê tông lõi thang/hầm"),
        new("S-Structure", "S-WALL-CONC-PATT", 250, "Continuous",   5,  5,  true,  "Hatch vách bê tông"),
        new("S-Structure", "S-BEAM-OVHD",      8,   "DASHED2",      9,  5,  true,  "Nét chiếu dầm kết cấu trên"),
        new("S-Structure", "S-SLAB-EDGE",      252, "Continuous",   18, 13, true,  "Mép sàn, ban công, ô văng"),

        // A-Wall (7)
        new("A-Wall", "A-WALL",            2,   "Continuous",       35, 25, true,  "Tường xây chính (200/220 mm)"),
        new("A-Wall", "A-WALL-PRTN",       4,   "Continuous",       30, 20, true,  "Tường ngăn (100/110/150 mm)"),
        new("A-Wall", "A-WALL-LOW",        7,   "Continuous",       18, 13, true,  "Tường lửng / không cắt qua"),
        new("A-Wall", "A-WALL-PATT",       251, "Continuous",       5,  5,  true,  "Hatch mặt cắt tường xây"),
        new("A-Wall", "A-WALL-GLAZ",       140, "Continuous",       15, 10, true,  "Vách kính cố định, vách tắm"),
        new("A-Wall", "A-WALL-FIN",        252, "Continuous",       9,  5,  true,  "Lớp tô trát, ốp gạch/đá"),
        new("A-Wall", "A-WALL-IDEN",       30,  "Continuous",       15, 10, true,  "Ký hiệu cấu tạo tường"),

        // A-Opening (6)
        new("A-Opening", "A-DOOR",         44,  "Continuous",       15, 10, true,  "Block cửa đi (khung & cánh)"),
        new("A-Opening", "A-DOOR-SWNG",    8,   "Continuous",       5,  5,  true,  "Cung quét hướng mở cửa đi"),
        new("A-Opening", "A-DOOR-IDEN",    30,  "Continuous",       15, 10, true,  "Ký hiệu mã cửa đi (D1, Đ1)"),
        new("A-Opening", "A-GLAZ",         140, "Continuous",       13, 9,  true,  "Block cửa sổ & cửa lùa kính"),
        new("A-Opening", "A-GLAZ-SILL",    252, "Continuous",       9,  5,  true,  "Bậu cửa sổ & tường dưới bậu"),
        new("A-Opening", "A-GLAZ-IDEN",    30,  "Continuous",       15, 10, true,  "Ký hiệu mã cửa sổ (W1, S1)"),

        // A-Detail-Floor (9)
        new("A-Detail-Floor", "A-DETL-HEVY", 7,   "Continuous",     25, 18, true,  "Nét thấy đậm (mặt đứng/cắt)"),
        new("A-Detail-Floor", "A-DETL-MEDM", 7,   "Continuous",     18, 13, true,  "Nét thấy trung bình"),
        new("A-Detail-Floor", "A-DETL-THIN", 152, "Continuous",     9,  5,  true,  "Nét mảnh chi tiết, khe ron"),
        new("A-Detail-Floor", "A-DETL-HIDN", 8,   "HIDDEN2",        9,  5,  true,  "Nét khuất phía dưới / sau"),
        new("A-Detail-Floor", "A-FLOR-STRS", 7,   "Continuous",     18, 13, true,  "Cầu thang, bậc, chiếu nghỉ"),
        new("A-Detail-Floor", "A-FLOR-HRAL", 252, "Continuous",     15, 10, true,  "Lan can ban công & cầu thang"),
        new("A-Detail-Floor", "A-FLOR-VOID", 8,   "Continuous",     9,  5,  true,  "Ô thông tầng, giếng trời"),
        new("A-Detail-Floor", "A-FLOR-OVHD", 8,   "DASHED2",        9,  5,  true,  "Hình chiếu mái đua, ban công"),
        new("A-Detail-Floor", "A-FLOR-PATT", 252, "Continuous",     5,  5,  true,  "Hatch lát gạch sàn"),

        // A-Ceiling (3)
        new("A-Ceiling", "A-CLNG",         253, "Continuous",       15, 10, true,  "Mép trần thạch cao, giật cấp"),
        new("A-Ceiling", "A-CLNG-PATT",    252, "Continuous",       5,  5,  true,  "Lưới trần thả / hatch trần"),
        new("A-Ceiling", "A-CLNG-LGHT",    30,  "Continuous",       13, 9,  true,  "Đèn trần, đèn hắt, miệng gió"),

        // A-Area (2)
        new("A-Area", "A-AREA-BDRY",       3,   "Continuous",       5,  5,  false, "Đa giác tính diện tích (NP)"),
        new("A-Area", "A-AREA-IDEN",       7,   "Continuous",       15, 10, true,  "Nhãn tên phòng & cốt NPT"),

        // A-Furn-Equip & MEP (6)
        new("A-Furn-Equip", "A-FURN",      146, "Continuous",       9,  5,  true,  "Nội thất rời: giường, sofa"),
        new("A-Furn-Equip", "A-FURN-CASE", 152, "Continuous",       13, 9,  true,  "Nội thất cố định: tủ bếp/áo"),
        new("A-Furn-Equip", "A-EQPM",      142, "Continuous",       9,  5,  true,  "Thiết bị gia dụng: bếp, tủ lạnh"),
        new("P-M-E-Ref",    "P-SANR-FIXT", 142, "Continuous",       9,  5,  true,  "Thiết bị vệ sinh: WC, lavabo"),
        new("P-M-E-Ref",    "M-SHFT-DUCT", 210, "Continuous",       13, 9,  true,  "Hộp kỹ thuật / hộp gen"),
        new("P-M-E-Ref",    "E-POWR-SYMB", 210, "Continuous",       9,  5,  true,  "Ổ cắm, công tắc tham chiếu"),

        // L-C-Site (5)
        new("L-C-Site", "L-PLNT",          76,  "Continuous",       9,  5,  true,  "Cây xanh, tiểu cảnh, bồn hoa"),
        new("L-C-Site", "L-SITE-PATT",     250, "Continuous",       5,  5,  true,  "Hatch sân vườn, đường dạo"),
        new("L-C-Site", "C-PROP-BDRY",     1,   "ACAD_ISO03W100",   50, 35, true,  "Ranh giới khu đất"),
        new("L-C-Site", "C-PROP-CGDD",     1,   "ACAD_ISO04W100",   50, 35, true,  "Chỉ giới đường đỏ (CGĐĐ)"),
        new("L-C-Site", "C-PROP-CGXD",     6,   "ACAD_ISO05W100",   50, 35, true,  "Chỉ giới xây dựng (CGXD)")
    ];

    public static readonly HashSet<string> StandardLayerNames =
        new(Layers.Select(l => l.Name), StringComparer.OrdinalIgnoreCase);

    public static LineWeight ToAcadLineWeight(int hundredthsMm) => hundredthsMm switch
    {
        <= 5 => LineWeight.LineWeight005,
        <= 9 => LineWeight.LineWeight009,
        <= 10 => LineWeight.LineWeight009,
        <= 13 => LineWeight.LineWeight013,
        <= 15 => LineWeight.LineWeight015,
        <= 18 => LineWeight.LineWeight018,
        <= 20 => LineWeight.LineWeight020,
        <= 25 => LineWeight.LineWeight025,
        <= 30 => LineWeight.LineWeight030,
        <= 35 => LineWeight.LineWeight035,
        <= 40 => LineWeight.LineWeight040,
        _ => LineWeight.LineWeight050
    };

    public static string AciToHex(short aci) => aci switch
    {
        1 => "#EF4444",
        2 => "#FACC15",
        3 => "#22C55E",
        4 => "#22D3EE",
        5 => "#3B82F6",
        6 => "#D946EF",
        7 => "#E2E8F0",
        8 => "#64748B",
        9 => "#94A3B8",
        30 => "#F97316",
        37 => "#FB923C",
        44 => "#D97706",
        60 => "#A3E635",
        76 => "#4ADE80",
        140 => "#38BDF8",
        142 => "#06B6D4",
        146 => "#60A5FA",
        152 => "#38BDF8",
        185 => "#818CF8",
        210 => "#E879F9",
        250 => "#52525B",
        251 => "#71717A",
        252 => "#A1A1AA",
        253 => "#D4D4D8",
        _ => "#CBD5E1"
    };

    public static void EnsureStandardLinetypes(Database db, Transaction tr)
    {
        var ltTable = (LinetypeTable)tr.GetObject(db.LinetypeTableId, OpenMode.ForRead);
        foreach (var lt in RequiredLinetypes)
        {
            if (ltTable.Has(lt)) continue;
            try { db.LoadLineTypeFile(lt, "acadiso.lin"); } catch { /* ignore if unavailable */ }
        }
    }

    public static ObjectId EnsureTextStyle(Database db, Transaction tr, string styleName = "ARIAL", bool bold = false)
    {
        var tsTable = (TextStyleTable)tr.GetObject(db.TextStyleTableId, OpenMode.ForRead);
        if (tsTable.Has(styleName)) return tsTable[styleName];
        tsTable.UpgradeOpen();
        var rec = new TextStyleTableRecord
        {
            Name = styleName,
            Font = new Autodesk.AutoCAD.GraphicsInterface.FontDescriptor("Arial", bold, false, 0, 0),
            TextSize = 0.0
        };
        var id = tsTable.Add(rec);
        tr.AddNewlyCreatedDBObject(rec, true);
        return id;
    }

    public static ObjectId EnsureLayer(Database db, Transaction tr, string layerName, bool useA3Profile = false)
    {
        var spec = Layers.FirstOrDefault(l => l.Name.Equals(layerName, StringComparison.OrdinalIgnoreCase));
        var ltTable = (LinetypeTable)tr.GetObject(db.LinetypeTableId, OpenMode.ForRead);
        var layTable = (LayerTable)tr.GetObject(db.LayerTableId, OpenMode.ForRead);

        LayerTableRecord rec;
        ObjectId id;
        if (layTable.Has(layerName))
        {
            id = layTable[layerName];
            rec = (LayerTableRecord)tr.GetObject(id, OpenMode.ForWrite);
        }
        else
        {
            layTable.UpgradeOpen();
            rec = new LayerTableRecord { Name = spec?.Name ?? layerName };
            id = layTable.Add(rec);
            tr.AddNewlyCreatedDBObject(rec, true);
        }

        if (spec is not null)
        {
            rec.Color = AcadColor.FromColorIndex(ColorMethod.ByAci, spec.ColorIndex);
            rec.LineWeight = ToAcadLineWeight(useA3Profile ? spec.LineweightA3 : spec.LineweightA0);
            rec.IsPlottable = spec.Plottable;
            if (ltTable.Has(spec.Linetype))
                rec.LinetypeObjectId = ltTable[spec.Linetype];
        }
        return id;
    }
}
