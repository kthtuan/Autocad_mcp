# Bộ Danh sách Layer Chuẩn Kiến trúc BIM / ISO 13567 / Revit (`v2.0`)

- **File JSON cấu hình máy đọc:** `standards/kts-bim-iso13567-layers.json`
- **File Template AutoCAD đã dựng sẵn (58 layer + 0 entity rác):** `KTS_BIM_ISO13567_ARCH_v2.dwt`
- **Chuẩn hệ mét:** `MEASUREMENT = 1` (ISO Metric), `INSUNITS = 4` (mm), `LUNITS = 2`, `LTSCALE = 1.0`
- **Font & DimStyle:** `ARIAL` (`arial.ttf`), `ARIAL-BOLD` (`arialbd.ttf`); `KTS-1-20`, `KTS-1-50`, `KTS-1-100`, `KTS-1-200`
- **Nguyên tắc hình học bắt buộc:** Tường/Cột/Vách dùng **100% Closed `LWPOLYLINE`**; Cửa/Nội thất/Thiết bị/Ký hiệu dùng **100% `BlockReference`** (nét trong block ở layer `0`, màu `ByLayer`).

## Cơ chế cập nhật nét in linh hoạt cho mọi khổ giấy A4 → A0

Chỉ dùng **1 bộ 58 Layer duy nhất** cho mọi khổ giấy. Trong file `.ctb` (monochrome), đặt **tất cả màu ACI dùng `Lineweight = Use object lineweight`** (riêng màu `250..254` in xám `55–65%` cho hatch/nền). Khi đổi khổ giấy có 2 cách:
1. **Cách nhanh nhất khi in (Plot Dialog):** Để mặc định bậc nét `A0/A1/A2` trên bản vẽ; khi in thu nhỏ xuống **A3 / A4**, tích chọn **`Scale lineweights`** → toàn bộ nét tự co tỷ lệ theo khổ giấy, không bị bết.
2. **Cách đổi hàng loạt qua MCP (`manage_layers`) theo 2 profile trong `kts-bim-iso13567-layers.json`:**

| Bậc nét gốc (`A0 / A1 / A2`) | Bậc nét thu gọn (`A3 / A4`) | Nhóm đối tượng áp dụng |
|---:|---:|---|
| `0.50 mm` | `0.35 mm` | Khung tên bao ngoài, Ranh đất, CGĐĐ, CGXD |
| `0.40 mm` | `0.25 mm` | Cột kết cấu, Vách BTCT |
| `0.35 mm` | `0.25 mm` | Tường xây cắt chính |
| `0.30 mm` | `0.20 mm` | Tường ngăn phòng |
| `0.25 mm` | `0.18 mm` | Tiêu đề, Nét thấy đậm, Đám mây sửa đổi |
| `0.18 mm` | `0.13 mm` | Nét thấy trung bình, Cầu thang, Mép sàn |
| `0.15 mm` | `0.10 mm` | Cửa đi, Ghi chú, Ký hiệu, Trần, Lan can |
| `0.13 mm` | `0.09 mm` | Cửa sổ, Tủ cố định, Đèn, Bảng thống kê |
| `0.09 mm` | `0.05 mm` | Trục, Dim chính, Nội thất, Vệ sinh, Khuất |
| `0.05 mm` | `0.05 mm` | Hatch, Dim phụ, Trục phụ, Lát gạch |

---

## 1. Nhóm `G` — Tổng quát, Lưới trục, Kích thước, Ghi chú & Khung tên (14 layers)

| Layer chuẩn BIM/ISO | Màu ACI | Linetype | Nét in (mm) | In? | Ánh xạ Revit Category | Layer `DQM_ISO` cũ | Công dụng |
|---|---:|---|---:|---|---|---|---|
| `G-GRID` | 185 | `CENTER` | 0.09 | Có | Grids | `DQM_TRUC` | Lưới trục kết cấu chính |
| `G-GRID-SUB` | 8 | `CENTER2` | 0.05 | Có | Grids (Secondary) | `DQM_TRUC` | Lưới trục phụ / tim tường |
| `G-GRID-IDEN` | 30 | `Continuous` | 0.15 | Có | Grid Heads | `DQM_KY HIEU` | Ký hiệu đầu trục (Block + `GRID`) |
| `G-ANNO-DIMS` | 37 | `Continuous` | 0.09 | Có | Dimensions | `DQM_DIM` | Kích thước trục & tổng thể |
| `G-ANNO-DIMS-INTR` | 252 | `Continuous` | 0.05 | Có | Dimensions (Interior) | `DQM_DIM` | Kích thước thông thủy & nội thất |
| `G-ANNO-NOTE` | 7 | `Continuous` | 0.15 | Có | Text Notes | `DQM_GHI CHU` | Ghi chú & MLeader chỉ dẫn |
| `G-ANNO-TITL` | 7 | `Continuous` | 0.25 | Có | View Titles | `DQM_GHI CHU` | Tên mặt bằng / mặt đứng / mặt cắt |
| `G-ANNO-SYMB` | 30 | `Continuous` | 0.15 | Có | Generic Annotations | `DQM_KY HIEU` | Dấu cắt, cốt cao độ, mũi tên nhìn |
| `G-ANNO-REVS` | 1 | `Continuous` | 0.25 | Có | Revision Clouds | *(mới)* | Đám mây sửa đổi Revision |
| `G-ANNO-TABL` | 7 | `Continuous` | 0.13 | Có | Schedule Graphics | `DQM_GHI CHU` | Bảng thống kê cửa, phòng, danh mục |
| `G-ANNO-TBLK-OUTR` | 60 | `Continuous` | 0.50 | Có | Title Blocks (Border) | `DQM_KHUNG TEN 1` | Khung tên nét bao đậm |
| `G-ANNO-TBLK-INNR` | 8 | `Continuous` | 0.18 | Có | Title Blocks (Lines) | `DQM_KHUNG TEN 2` | Khung tên nét chia ô |
| `G-ANNO-TBLK-TEXT` | 9 | `Continuous` | 0.13 | Có | Title Blocks (Text) | `DQM_KHUNG TEN 3` | Chữ & thuộc tính khung tên |
| `G-ANNO-NPLT` | 5 | `Continuous` | 0.05 | **Không** | Viewports / Ref Planes | `DEFPOINTS` | Nét gióng & khung Viewport không in |

## 2. Nhóm `S` — Kết cấu tham chiếu (6 layers)

| Layer chuẩn BIM/ISO | Màu ACI | Linetype | Nét in (mm) | In? | Ánh xạ Revit Category | Layer `DQM_ISO` cũ | Công dụng |
|---|---:|---|---:|---|---|---|---|
| `S-COLS` | 1 | `Continuous` | 0.40 | Có | Structural Columns | `DQM_COT_VACH` | Cột kết cấu (Closed Polyline) |
| `S-COLS-PATT` | 1 | `Continuous` | 0.05 | Có | Structural Columns (Cut) | `DQM_HACH BT` | Hatch đặc / bê tông cột |
| `S-WALL-CONC` | 1 | `Continuous` | 0.40 | Có | Structural Walls | `DQM_COT_VACH` | Vách BTCT lõi thang / tầng hầm |
| `S-WALL-CONC-PATT` | 250 | `Continuous` | 0.05 | Có | Structural Walls (Cut) | `DQM_HACH BT` | Hatch vách BTCT |
| `S-BEAM-OVHD` | 8 | `DASHED2` | 0.09 | Có | Structural Framing (Overhead) | `DQM_KHUAT` | Nét chiếu dầm phía trên |
| `S-SLAB-EDGE` | 252 | `Continuous` | 0.18 | Có | Floors (Slab Edges) | `DQM_THAY` | Mép sàn kết cấu, ban công, ô văng |

## 3. Nhóm `A-WALL` — Tường & Vách ngăn (7 layers)

| Layer chuẩn BIM/ISO | Màu ACI | Linetype | Nét in (mm) | In? | Ánh xạ Revit Category | Layer `DQM_ISO` cũ | Công dụng |
|---|---:|---|---:|---|---|---|---|
| `A-WALL` | 2 | `Continuous` | 0.35 | Có | Walls (Exterior / Main) | `DQM_TUONG` | Tường xây chính 200/220 mm |
| `A-WALL-PRTN` | 4 | `Continuous` | 0.30 | Có | Walls (Interior Partition) | `DQM_TUONG` | Tường ngăn phòng 100/110/150 mm |
| `A-WALL-LOW` | 7 | `Continuous` | 0.18 | Có | Walls (Low / Projection) | `DQM_THAY` | Tường lửng / tường thấy không cắt |
| `A-WALL-PATT` | 251 | `Continuous` | 0.05 | Có | Walls (Cut Pattern) | `DQM_HATCH` | Hatch mặt cắt tường xây |
| `A-WALL-GLAZ` | 140 | `Continuous` | 0.15 | Có | Curtain Walls / Glass | `DQM_CUA` | Vách kính cố định, vách tắm kính |
| `A-WALL-FIN` | 252 | `Continuous` | 0.09 | Có | Walls (Finish Layer) | `DQM_MANH` | Lớp tô trát, ốp gạch/đá |
| `A-WALL-IDEN` | 30 | `Continuous` | 0.15 | Có | Wall Tags | `DQM_KY HIEU` | Ký hiệu cấu tạo tường (`W1, W2`) |

## 4. Nhóm `A-DOOR` & `A-GLAZ` — Cửa đi, Cửa sổ & Tag (6 layers)

| Layer chuẩn BIM/ISO | Màu ACI | Linetype | Nét in (mm) | In? | Ánh xạ Revit Category | Layer `DQM_ISO` cũ | Công dụng |
|---|---:|---|---:|---|---|---|---|
| `A-DOOR` | 44 | `Continuous` | 0.15 | Có | Doors | `DQM_CUA` | Block cửa đi (khung & cánh) |
| `A-DOOR-SWNG` | 8 | `Continuous` | 0.05 | Có | Doors (Plan Swing) | `DQM_CUA` | Cung quét hướng mở cửa đi |
| `A-DOOR-IDEN` | 30 | `Continuous` | 0.15 | Có | Door Tags | `DQM_KY HIEU` | Tag ký hiệu cửa đi (`D1, Đ1`) |
| `A-GLAZ` | 140 | `Continuous` | 0.13 | Có | Windows | `DQM_CUA` | Block cửa sổ & cửa lùa kính |
| `A-GLAZ-SILL` | 252 | `Continuous` | 0.09 | Có | Windows (Sill) | `DQM_THAY` | Bậu cửa sổ & nét tường thấy dưới bậu |
| `A-GLAZ-IDEN` | 30 | `Continuous` | 0.15 | Có | Window Tags | `DQM_KY HIEU` | Tag ký hiệu cửa sổ (`W1, S1`) |

## 5. Nhóm `A-DETL`, `A-FLOR`, `A-CLNG`, `A-AREA` — Nét thể hiện phân cấp, Cầu thang, Trần & Phòng (14 layers)

| Layer chuẩn BIM/ISO | Màu ACI | Linetype | Nét in (mm) | In? | Ánh xạ Revit Category | Layer `DQM_ISO` cũ | Công dụng |
|---|---:|---|---:|---|---|---|---|
| `A-DETL-HEVY` | 7 | `Continuous` | 0.25 | Có | Detail Items (Heavy) | `DQM_THAY` | Nét thấy đậm (mảng khối chính mặt đứng/cắt) |
| `A-DETL-MEDM` | 7 | `Continuous` | 0.18 | Có | Detail Items (Medium) | `DQM_THAY` | Nét thấy trung bình (bậc, gờ, khung phụ) |
| `A-DETL-THIN` | 152 | `Continuous` | 0.09 | Có | Detail Items (Thin) | `DQM_MANH` | Nét mảnh chi tiết, khe ron, đường phân vị |
| `A-DETL-HIDN` | 8 | `HIDDEN2` | 0.09 | Có | Hidden Lines | `DQM_KHUAT` | Nét khuất phía dưới / sau vật cản |
| `A-FLOR-STRS` | 7 | `Continuous` | 0.18 | Có | Stairs | `DQM_THAY` | Bậc thang, chiếu nghỉ, nét cắt thang |
| `A-FLOR-HRAL` | 252 | `Continuous` | 0.15 | Có | Railings | `DQM_THAY` | Lan can ban công, lan can cầu thang |
| `A-FLOR-VOID` | 8 | `Continuous` | 0.09 | Có | Shaft Openings | `DQM_MANH` | Ô thông tầng, giếng trời + nét chéo X |
| `A-FLOR-OVHD` | 8 | `DASHED2` | 0.09 | Có | Roofs / Overhangs | `DQM_KHUAT` | Mái che, ô văng, ban công tầng trên chiếu xuống |
| `A-FLOR-PATT` | 252 | `Continuous` | 0.05 | Có | Floors (Surface Pattern) | `DQM_SAN` | Hatch lát gạch & viên gạch xuất phát |
| `A-CLNG` | 253 | `Continuous` | 0.15 | Có | Ceilings | `DQM_TRAN` | Mép trần thạch cao, giật cấp, khe rèm |
| `A-CLNG-PATT` | 252 | `Continuous` | 0.05 | Có | Ceilings (Pattern) | `DQM_HATCH MO` | Lưới trần thả / hatch trần |
| `A-CLNG-LGHT` | 30 | `Continuous` | 0.13 | Có | Lighting Fixtures | `DQM_MEP` | Đèn trần, quạt trần, miệng gió |
| `A-AREA-BDRY` | 3 | `Continuous` | 0.05 | **Không** | Rooms (Area Boundary) | `DQM_RANH GIOI` | Đa giác kín tính diện tích phòng (không in) |
| `A-AREA-IDEN` | 7 | `Continuous` | 0.15 | Có | Room Tags | `DQM_GHI CHU` | Nhãn phòng + cốt nền `NPT` + diện tích |

## 6. Nhóm `A-FURN`, `A-EQPM`, `P/M/E` & `L/C` — Nội thất, Thiết bị, MEP & Khu đất (11 layers)

| Layer chuẩn BIM/ISO | Màu ACI | Linetype | Nét in (mm) | In? | Ánh xạ Revit Category | Layer `DQM_ISO` cũ | Công dụng |
|---|---:|---|---:|---|---|---|---|
| `A-FURN` | 146 | `Continuous` | 0.09 | Có | Furniture | `DQM_VAT DUNG` | Nội thất rời: giường, sofa, bàn ghế |
| `A-FURN-CASE` | 152 | `Continuous` | 0.13 | Có | Casework | `DQM_VAT DUNG` | Nội thất cố định: tủ bếp, tủ áo, kệ TV |
| `A-EQPM` | 142 | `Continuous` | 0.09 | Có | Specialty Equipment | `DQM_VAT DUNG` | Bếp nấu, chậu rửa, tủ lạnh, máy giặt |
| `P-SANR-FIXT` | 142 | `Continuous` | 0.09 | Có | Plumbing Fixtures | `DQM_TB WC` | Bồn cầu, lavabo, sen tắm, phễu sàn |
| `M-SHFT-DUCT` | 210 | `Continuous` | 0.13 | Có | Mechanical / Shaft Ducts | `DQM_MEP` | Hộp kỹ thuật / gen điện nước |
| `E-POWR-SYMB` | 210 | `Continuous` | 0.09 | Có | Electrical Fixtures | `DQM_MEP` | Ổ cắm, công tắc, tủ điện tham chiếu |
| `L-PLNT` | 76 | `Continuous` | 0.09 | Có | Planting | `DQM_CAY XANH` | Cây xanh, bồn hoa, tiểu cảnh |
| `L-SITE-PATT` | 250 | `Continuous` | 0.05 | Có | Site (Surface Pattern) | `DQM_HATCH_SITE` | Hatch sân vườn, đường dạo, sỏi |
| `C-PROP-BDRY` | 1 | `ACAD_ISO03W100` | 0.50 | Có | Site (Property Lines) | `DQM_RANH DAT` | Ranh giới khu đất |
| `C-PROP-CGDD` | 1 | `ACAD_ISO04W100` | 0.50 | Có | Site (Red Line) | `DQM_CGDD` | Chỉ giới đường đỏ (CGĐĐ) |
| `C-PROP-CGXD` | 6 | `ACAD_ISO05W100` | 0.50 | Có | Site (Setback) | `DQM_CGXD` | Chỉ giới xây dựng (CGXD) |
