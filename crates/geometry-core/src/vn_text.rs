//! AutoCAD text formatting stripper and Vietnamese legacy font (VNI-Windows / TCVN3)
//! to Unicode normalizer for real architectural DWG drawings.

use project_schema::{CadEntity, EntityGeometry};

/// Result of normalizing raw AutoCAD text/MText content (P0.5.4: preserves raw_text,
/// normalized_text, encoding_detected, and detection confidence without mutating DWG).
#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedCadText {
    pub raw_text: String,
    pub plain_text: String,
    pub detected_encoding: String,
    pub confidence: f64,
}

/// Strip AutoCAD MText formatting codes (`{\f...;...}`, `\A1;`, `\H...;`, `\C...;`, `\P`)
/// and standard `%%` control codes (`%%U`, `%%O`, `%%C` -> `Ø`, `%%D` -> `°`, `%%P` -> `±`).
pub fn strip_autocad_format_codes(raw: &str) -> String {
    let mut s = raw
        .replace("\\P", "\n")
        .replace("\\p", "\n")
        .replace("\\~", " ")
        .replace("%%U", "")
        .replace("%%u", "")
        .replace("%%O", "")
        .replace("%%o", "")
        .replace("%%C", "Ø")
        .replace("%%c", "Ø")
        .replace("%%D", "°")
        .replace("%%d", "°")
        .replace("%%P", "±")
        .replace("%%p", "±")
        .replace("%%%", "%");

    // Strip MText inline escape sequences like \fArial|b0|i0; \H1.5x; \C1; \A1; \Q15; \W0.8; \T1.1; \L \l
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '{' || ch == '}' {
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                '\\' | '{' | '}' => {
                    out.push(next);
                    i += 2;
                    continue;
                }
                'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {
                    i += 2;
                    continue;
                }
                'f' | 'F' | 'H' | 'h' | 'C' | 'c' | 'A' | 'a' | 'Q' | 'q' | 'W' | 'w' | 'T' | 't'
                | 'p' => {
                    // Advance until ';'
                    i += 2;
                    while i < chars.len() && chars[i] != ';' {
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == ';' {
                        i += 1;
                    }
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
        i += 1;
    }
    s = out;
    s.trim().to_string()
}

/// Heuristic detector for VNI-Windows encoded Vietnamese text (very common in VN CAD drawings
/// using `.VNI-Helve`, `VNI-Times`, `VNI-Aptima`, `VNI-Helve-Condense` fonts).
/// Scores exclusive 2-char VNI vowel+tone pairs higher than single ambiguous chars like `'ñ'`
/// (which also means `'ủ'` in TCVN3!).
fn vni_windows_score(s: &str) -> i32 {
    if s.chars().any(|c| ('\u{0102}'..='\u{1EFF}').contains(&c)) {
        return 0;
    }
    let strong_2char = [
        "AØ", "AÙ", "AÛ", "AÕ", "AÏ", "AÂ", "AÊ", "AÁ", "AÀ", "AÅ", "AÃ", "AÄ",
        "AÉ", "AÈ", "AÚ", "AÜ", "AË", "EØ", "EÙ", "EÛ", "EÕ", "EÏ", "EÂ", "EÁ", "EÀ", "EÅ", "EÃ",
        "EÄ", "OØ", "OÙ", "OÛ", "OÕ", "OÏ", "OÂ", "OÁ", "OÀ", "OÅ", "OÃ", "OÄ", "ÔÙ", "ÔØ", "ÔÛ",
        "ÔÕ", "ÔÏ", "UØ", "UÙ", "UÛ", "UÕ", "UÏ", "ÖÙ", "ÖØ", "ÖÛ", "ÖÕ", "ÖÏ", "YØ", "YÙ", "YÛ",
        "YÕ", "YÏ", "aø", "aù", "aû", "aõ", "aï", "aâ", "aê", "aá", "aà", "aå", "aã", "aä", "aé",
        "aè", "aú", "aü", "aë", "eø", "eù", "eû", "eõ", "eï", "eâ", "eá", "eà", "eå", "eã", "eä",
        "oø", "où", "oû", "oõ", "oï", "oâ", "oá", "oà", "oå", "oã", "oä", "ôù", "ôø", "ôû", "ôõ",
        "ôï", "uø", "uù", "uû", "uõ", "uï", "öù", "öø", "öû", "öõ", "öï", "yø", "yù", "yû", "yõ",
        "yï",
    ];
    let mut score = 0;
    for sig in strong_2char {
        if s.contains(sig) {
            score += 4;
        }
    }
    // Exclusive VNI uppercase/special markers (`Ñ` for Đ, `Ö`/`ö` for Ư/ư — note `ö` in TCVN3 is `ử` so weight mildly)
    if s.contains('Ñ') {
        score += 3;
    }
    if s.contains('Ö') {
        score += 2;
    }
    // Common short VNI 1-char accented-I syllables (e.g., `VÒ TRÍ` = `VỊ TRÍ`, `ÑÔN VÒ` = `ĐƠN VỊ`, `CHÒ`, `BÒ`, `TÆ`, `TRÍ`)
    // that otherwise lose to TCVN3 secondary-byte tie-breaks when no 2-char VNI vowel pair is present.
    let vni_i_syllables = [
        "VÒ", "vò", "CHÒ", "chò", "BÒ", "bò", "THÒ", "thò", "TÒ", "tò",
        "VÆ", "væ", "TÆ", "tæ", "CHÆ", "chæ", "MÓ", "mó", "VÓ", "vó", "KÓ", "kó",
    ];
    for word in s.split(|c: char| !c.is_alphabetic()) {
        if vni_i_syllables.contains(&word) {
            score += 3;
        }
    }
    // Ambiguous `'ñ'` (`đ` in VNI vs `ủ` in TCVN3): only counts +1 when NO exclusive TCVN3 marker exists!
    if s.contains('ñ') {
        score += 1;
    }
    score
}

/// Convert VNI-Windows encoded string into standard UTF-8 Unicode Vietnamese (single-pass lookahead so
/// emitted Unicode characters are never re-mapped by 1-char VNI rules).
pub fn vni_to_unicode(input: &str) -> String {
    const MAP_2: &[(char, char, char)] = &[
        // Uppercase A / Â / Ă
        ('A', 'Ù', 'Á'), ('A', 'Ø', 'À'), ('A', 'Û', 'Ả'), ('A', 'Õ', 'Ã'), ('A', 'Ï', 'Ạ'),
        ('A', 'Â', 'Â'), ('A', 'Á', 'Ấ'), ('A', 'À', 'Ầ'), ('A', 'Å', 'Ẩ'), ('A', 'Ã', 'Ẫ'), ('A', 'Ä', 'Ậ'),
        ('A', 'Ê', 'Ă'), ('A', 'É', 'Ắ'), ('A', 'È', 'Ằ'), ('A', 'Ú', 'Ẳ'), ('A', 'Ü', 'Ẵ'), ('A', 'Ë', 'Ặ'),
        // Lowercase a / â / ă
        ('a', 'ù', 'á'), ('a', 'ø', 'à'), ('a', 'û', 'ả'), ('a', 'õ', 'ã'), ('a', 'ï', 'ạ'),
        ('a', 'â', 'â'), ('a', 'á', 'ấ'), ('a', 'à', 'ầ'), ('a', 'å', 'ẩ'), ('a', 'ã', 'ẫ'), ('a', 'ä', 'ậ'),
        ('a', 'ê', 'ă'), ('a', 'é', 'ắ'), ('a', 'è', 'ằ'), ('a', 'ú', 'ẳ'), ('a', 'ü', 'ẵ'), ('a', 'ë', 'ặ'),
        // Uppercase E / Ê
        ('E', 'Ù', 'É'), ('E', 'Ø', 'È'), ('E', 'Û', 'Ẻ'), ('E', 'Õ', 'Ẽ'), ('E', 'Ï', 'Ẹ'),
        ('E', 'Â', 'Ê'), ('E', 'Á', 'Ế'), ('E', 'À', 'Ề'), ('E', 'Å', 'Ể'), ('E', 'Ã', 'Ễ'), ('E', 'Ä', 'Ệ'),
        // Lowercase e / ê
        ('e', 'ù', 'é'), ('e', 'ø', 'è'), ('e', 'û', 'ẻ'), ('e', 'õ', 'ẽ'), ('e', 'ï', 'ẹ'),
        ('e', 'â', 'ê'), ('e', 'á', 'ế'), ('e', 'à', 'ề'), ('e', 'å', 'ể'), ('e', 'ã', 'ễ'), ('e', 'ä', 'ệ'),
        // Uppercase O / Ô / Ơ
        ('O', 'Ù', 'Ó'), ('O', 'Ø', 'Ò'), ('O', 'Û', 'Ỏ'), ('O', 'Õ', 'Õ'), ('O', 'Ï', 'Ọ'),
        ('O', 'Â', 'Ô'), ('O', 'Á', 'Ố'), ('O', 'À', 'Ồ'), ('O', 'Å', 'Ổ'), ('O', 'Ã', 'Ỗ'), ('O', 'Ä', 'Ộ'),
        ('Ô', 'Ù', 'Ớ'), ('Ô', 'Ø', 'Ờ'), ('Ô', 'Û', 'Ở'), ('Ô', 'Õ', 'Ỡ'), ('Ô', 'Ï', 'Ợ'),
        // Lowercase o / ô / ơ
        ('o', 'ù', 'ó'), ('o', 'ø', 'ò'), ('o', 'û', 'ỏ'), ('o', 'õ', 'õ'), ('o', 'ï', 'ọ'),
        ('o', 'â', 'ô'), ('o', 'á', 'ố'), ('o', 'à', 'ồ'), ('o', 'å', 'ổ'), ('o', 'ã', 'ỗ'), ('o', 'ä', 'ộ'),
        ('ô', 'ù', 'ớ'), ('ô', 'ø', 'ờ'), ('ô', 'û', 'ở'), ('ô', 'õ', 'ỡ'), ('ô', 'ï', 'ợ'),
        // Uppercase U / Ư
        ('U', 'Ù', 'Ú'), ('U', 'Ø', 'Ù'), ('U', 'Û', 'Ủ'), ('U', 'Õ', 'Ũ'), ('U', 'Ï', 'Ụ'),
        ('Ö', 'Ù', 'Ứ'), ('Ö', 'Ø', 'Ừ'), ('Ö', 'Û', 'Ử'), ('Ö', 'Õ', 'Ữ'), ('Ö', 'Ï', 'Ự'),
        // Lowercase u / ư
        ('u', 'ù', 'ú'), ('u', 'ø', 'ù'), ('u', 'û', 'ủ'), ('u', 'õ', 'ũ'), ('u', 'ï', 'ụ'),
        ('ö', 'ù', 'ứ'), ('ö', 'ø', 'ừ'), ('ö', 'û', 'ử'), ('ö', 'õ', 'ữ'), ('ö', 'ï', 'ự'),
        // Uppercase / Lowercase Y
        ('Y', 'Ù', 'Ý'), ('Y', 'Ø', 'Ỳ'), ('Y', 'Û', 'Ỷ'), ('Y', 'Õ', 'Ỹ'), ('Y', 'Ï', 'Ỵ'),
        ('y', 'ù', 'ý'), ('y', 'ø', 'ỳ'), ('y', 'û', 'ỷ'), ('y', 'õ', 'ỹ'), ('y', 'ï', 'ỵ'),
    ];

    const MAP_1: &[(char, char)] = &[
        ('Ñ', 'Đ'), ('ñ', 'đ'),
        ('Ô', 'Ơ'), ('ô', 'ơ'),
        ('Ö', 'Ư'), ('ö', 'ư'),
        ('Í', 'Í'), ('Ì', 'Ì'), ('Æ', 'Ỉ'), ('Ó', 'Ĩ'), ('Ò', 'Ị'),
        ('í', 'í'), ('ì', 'ì'), ('æ', 'ỉ'), ('ó', 'ĩ'), ('ò', 'ị'),
    ];

    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() {
            let (c0, c1) = (chars[i], chars[i + 1]);
            if let Some(&(_, _, rep)) = MAP_2.iter().find(|&&(a, b, _)| a == c0 && b == c1) {
                out.push(rep);
                i += 2;
                continue;
            }
        }
        let c0 = chars[i];
        if let Some(&(_, rep)) = MAP_1.iter().find(|&&(a, _)| a == c0) {
            out.push(rep);
        } else {
            out.push(c0);
        }
        i += 1;
    }
    out
}

/// Heuristic scorer for TCVN3 (ABC `.VnArial`, `.VnTime`) encoded Vietnamese text.
/// Exclusive TCVN3 codepoints (`ß`, `®`, `§`, `µ`, `¶`, `¸`, `¹`, `¨`, `»`, `¼`, `½`, `¾`,
/// `©`, `ª`, `«`, `¬`, `\u{00AD}`, `Þ`, `þ`, `÷`, `×`, `¡..¦`) strongly disambiguate strings
/// like `"phßng ngñ 1"` (`phòng ngủ 1`) from VNI-Windows!
fn tcvn3_score(s: &str) -> i32 {
    if s.chars().any(|c| ('\u{0102}'..='\u{1EFF}').contains(&c)) {
        return 0;
    }
    let exclusive_tcvn = [
        '®', '§', 'µ', '¸', '¶', '·', '¹', '¨', '»', '¾', '¼', '½', 'Æ', '©', 'ª', '«', '¬',
        '¡', '¢', '£', '¤', '¥', '¦', 'ß', 'Þ', 'þ', '÷', '×', '\u{00AD}',
    ];
    let secondary_tcvn = ['Ç', 'È', 'É', 'Ê', 'Ë', 'Ì', 'Î', 'Ï', 'Ð', 'Ò', 'Ó', 'Õ', 'Ø', 'Ü', 'Ý', 'å', 'æ', 'ç', 'è', 'é', 'ê', 'ë', 'î', 'ï', 'ñ', 'ø'];
    let has_exclusive = s.chars().any(|ch| exclusive_tcvn.contains(&ch));
    // Valid ALL-CAPS Unicode Vietnamese strings containing ONLY Latin-1 uppercase accented vowels
    // (e.g., `"PHÒNG 02"`, `"TÒA NHÀ"`, `"KẾT"`, `"MÁI KÍNH"`, `"HÀNH LANG"`) have ZERO exclusive
    // TCVN3 markers and NO lowercase ASCII consonants; NEVER misclassify them as lowercase TCVN3!
    if !has_exclusive {
        let unicode_latin1_upper_vn = [
            'À', 'Á', 'Â', 'Ã', 'È', 'É', 'Ê', 'Ì', 'Í', 'Ò', 'Ó', 'Ô', 'Õ', 'Ù', 'Ú', 'Ý',
        ];
        let has_ascii_upper = s.chars().any(|c| c.is_ascii_uppercase());
        let has_ascii_lower = s.chars().any(|c| c.is_ascii_lowercase());
        let all_non_ascii_are_vn_upper = s
            .chars()
            .filter(|c| !c.is_ascii())
            .all(|c| unicode_latin1_upper_vn.contains(&c) || matches!(c, '±' | '²' | '³' | '°' | '×' | 'Ø'));
        if has_ascii_upper && !has_ascii_lower && all_non_ascii_are_vn_upper {
            return 0;
        }
    }
    let mut score = 0;
    for ch in s.chars() {
        if exclusive_tcvn.contains(&ch) {
            score += 4;
        } else if secondary_tcvn.contains(&ch) {
            score += 1;
        }
    }
    // Bonus when TCVN3 vowel markers occur inside ASCII consonant frames (e.g. "phßng", "ngñ", "lÇu")
    let lower = s.to_lowercase();
    if lower.contains("phßng") || lower.contains("ngñ") || lower.contains("mÆt") || lower.contains("b»ng") || lower.contains("lÇu") {
        score += 4;
    }
    score
}

/// Convert TCVN3 (ABC) encoded string into standard UTF-8 Unicode Vietnamese.
pub fn tcvn3_to_unicode(input: &str) -> String {
    const TCVN_MAP: &[(char, char)] = &[
        ('§', 'Đ'), ('®', 'đ'),
        ('¡', 'Ă'), ('¨', 'ă'),
        ('¢', 'Â'), ('©', 'â'),
        ('£', 'Ê'), ('ª', 'ê'),
        ('¤', 'Ô'), ('«', 'ô'),
        ('¥', 'Ơ'), ('¬', 'ơ'),
        ('¦', 'Ư'), ('\u{00AD}', 'ư'),
        ('µ', 'à'), ('¶', 'ả'), ('·', 'ã'), ('¸', 'á'), ('¹', 'ạ'),
        ('»', 'ằ'), ('¼', 'ẳ'), ('½', 'ẵ'), ('¾', 'ắ'), ('Æ', 'ặ'),
        ('Ç', 'ầ'), ('È', 'ẩ'), ('É', 'ẫ'), ('Ê', 'ấ'), ('Ë', 'ậ'),
        ('Ì', 'è'), ('Î', 'ẻ'), ('Ï', 'ẽ'), ('Ð', 'é'), ('Ñ', 'ẹ'),
        ('Ò', 'ề'), ('Ó', 'ể'), ('Ô', 'ễ'), ('Õ', 'ế'), ('Ö', 'ệ'),
        ('×', 'ì'), ('Ø', 'ỉ'), ('Ü', 'ĩ'), ('Ý', 'í'), ('Þ', 'ị'),
        ('ß', 'ò'), ('á', 'ỏ'), ('â', 'õ'), ('ã', 'ó'), ('ä', 'ọ'),
        ('å', 'ồ'), ('æ', 'ổ'), ('ç', 'ỗ'), ('è', 'ố'), ('é', 'ộ'),
        ('ê', 'ờ'), ('ë', 'ở'), ('ì', 'ỡ'), ('í', 'ớ'), ('î', 'ợ'),
        ('ï', 'ù'), ('ñ', 'ủ'), ('ò', 'ũ'), ('ó', 'ú'), ('ô', 'ụ'),
        ('õ', 'ừ'), ('ö', 'ử'), ('÷', 'ữ'), ('ø', 'ứ'), ('ù', 'ự'),
        ('ú', 'ỳ'), ('û', 'ỷ'), ('ü', 'ỹ'), ('ý', 'ý'), ('þ', 'ỵ'),
    ];
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mut mapped = ch;
        for &(from, to) in TCVN_MAP {
            if ch == from {
                mapped = to;
                break;
            }
        }
        out.push(mapped);
    }
    out
}

/// Normalize raw AutoCAD text into clean UTF-8 Unicode `plain_text` + detected encoding + confidence,
/// optionally guided by CAD `text_style` and `font_name` metadata (`VNI-*`, `.Vn*`, etc.).
pub fn normalize_cad_text_with_font(
    raw: &str,
    text_style: Option<&str>,
    font_name: Option<&str>,
) -> NormalizedCadText {
    let stripped = strip_autocad_format_codes(raw);
    let has_unicode_vn = stripped.chars().any(|c| ('\u{0102}'..='\u{1EFF}').contains(&c));
    if has_unicode_vn {
        return NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: stripped,
            detected_encoding: "unicode".into(),
            confidence: 0.99,
        };
    }
    if stripped.is_ascii() {
        return NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: stripped,
            detected_encoding: "ascii".into(),
            confidence: 0.99,
        };
    }

    // Font/style-guided disambiguation first when CAD TextStyle metadata is available
    let hint = format!(
        "{} {}",
        font_name.unwrap_or_default().to_lowercase(),
        text_style.unwrap_or_default().to_lowercase()
    );
    let is_vni_font = hint.contains("vni-") || hint.contains("vni_") || hint.contains("vni ");
    let is_tcvn_font = hint.contains(".vn") || hint.contains("vntime") || hint.contains("vnarial") || hint.contains("tcvn");
    if is_vni_font && !is_tcvn_font {
        return NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: vni_to_unicode(&stripped),
            detected_encoding: "vni_windows".into(),
            confidence: 0.98,
        };
    }
    if is_tcvn_font && !is_vni_font {
        return NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: tcvn3_to_unicode(&stripped),
            detected_encoding: "tcvn3".into(),
            confidence: 0.98,
        };
    }

    let t_score = tcvn3_score(&stripped);
    let v_score = vni_windows_score(&stripped);

    if t_score > 0 && t_score >= v_score {
        let conf = (0.75 + 0.05 * (t_score.min(5) as f64)).min(0.99);
        NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: tcvn3_to_unicode(&stripped),
            detected_encoding: "tcvn3".into(),
            confidence: conf,
        }
    } else if v_score > 0 {
        let conf = (0.75 + 0.05 * (v_score.min(5) as f64)).min(0.99);
        NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: vni_to_unicode(&stripped),
            detected_encoding: "vni_windows".into(),
            confidence: conf,
        }
    } else {
        NormalizedCadText {
            raw_text: raw.to_string(),
            plain_text: stripped,
            detected_encoding: "unicode".into(),
            confidence: 0.99,
        }
    }
}

/// Normalize raw AutoCAD text into clean UTF-8 Unicode `plain_text` + detected encoding + confidence.
pub fn normalize_cad_text(raw: &str) -> NormalizedCadText {
    normalize_cad_text_with_font(raw, None, None)
}

/// Populate `plain_text` & `detected_encoding` in-place on any text-bearing `CadEntity`.
pub fn normalize_entity_texts(entity: &mut CadEntity) {
    let text_style = entity
        .metadata
        .get("text_style")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let font_name = entity
        .metadata
        .get("font_name")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    match &mut entity.geometry {
        EntityGeometry::Text {
            content,
            plain_text,
            detected_encoding,
            ..
        } => {
            let norm = normalize_cad_text_with_font(
                content,
                text_style.as_deref(),
                font_name.as_deref(),
            );
            *plain_text = Some(norm.plain_text);
            *detected_encoding = Some(norm.detected_encoding);
        }
        EntityGeometry::Leader {
            annotation_text: Some(raw),
            plain_text,
            ..
        } => {
            *plain_text = Some(normalize_cad_text(raw).plain_text);
        }
        EntityGeometry::MLeader {
            text, plain_text, ..
        } => {
            if !text.is_empty() {
                *plain_text = Some(normalize_cad_text(text).plain_text);
            }
        }
        EntityGeometry::Table { cells, .. } => {
            for row in cells.iter_mut() {
                for cell in row.iter_mut() {
                    if !cell.is_empty() {
                        *cell = normalize_cad_text(cell).plain_text;
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_real_vietnamese_vni_cad_strings() {
        let cases = [
            ("HAÀM", "HẦM", "vni_windows"),
            ("Ram doác", "Ram dốc", "vni_windows"),
            ("P. KYÕ THUAÄT", "P. KỸ THUẬT", "vni_windows"),
            ("P.KYÛ THUAÄT", "P.KỶ THUẬT", "vni_windows"),
            ("VÒ TRÍ - LOCATION:", "VỊ TRÍ - LOCATION:", "vni_windows"),
            (
                "%%UMAËT BAÈNG MOÙNG, ÑAØ KIEÀNG - TL:1/100",
                "MẶT BẰNG MÓNG, ĐÀ KIỀNG - TL:1/100",
                "vni_windows",
            ),
            ("KHOAÛNG LUØI XAÂY DÖÏNG", "KHOẢNG LÙI XÂY DỰNG", "vni_windows"),
            ("%%UHỒ SƠ THIẾT KẾ", "HỒ SƠ THIẾT KẾ", "unicode"),
            ("{\\fArial|b1;\\H250;P. KHÁCH}", "P. KHÁCH", "unicode"),
        ];
        for (raw, expected, enc) in cases {
            let res = normalize_cad_text(raw);
            assert_eq!(res.plain_text, expected, "raw={raw}");
            assert_eq!(res.detected_encoding, enc, "raw={raw}");
        }
        // Font-guided decoding resolves short ambiguous strings deterministically
        let guided_vni = normalize_cad_text_with_font("VÒ TRÍ", Some("VNI_STYLE"), Some("VNI-Helve"));
        assert_eq!(guided_vni.detected_encoding, "vni_windows");
        assert_eq!(guided_vni.plain_text, "VỊ TRÍ");
        let guided_tcvn = normalize_cad_text_with_font("ngñ", Some("ABC_STYLE"), Some(".VnArial"));
        assert_eq!(guided_tcvn.detected_encoding, "tcvn3");
        assert_eq!(guided_tcvn.plain_text, "ngủ");
    }

    #[test]
    fn decodes_tcvn3_with_ambiguous_ntilde_and_beta_without_vni_misdetection() {
        let norm = normalize_cad_text("phßng ngñ 1 ");
        assert_eq!(norm.detected_encoding, "tcvn3");
        assert_eq!(norm.plain_text, "phòng ngủ 1");
        assert_eq!(norm.raw_text, "phßng ngñ 1 ");
        assert!(norm.confidence >= 0.85);

        let norm2 = normalize_cad_text("thay ®å");
        assert_eq!(norm2.detected_encoding, "tcvn3");
        assert_eq!(norm2.plain_text, "thay đồ");

        let norm3 = normalize_cad_text("%%UmÆt b»ng bè trÝ NéI THÊT lÇu 1");
        assert_eq!(norm3.detected_encoding, "tcvn3");
        assert!(norm3.plain_text.to_lowercase().contains("mặt bằng bố trí"));
        assert!(norm3.plain_text.to_lowercase().contains("lầu 1"));
    }

    #[test]
    fn preserves_uppercase_unicode_vietnamese_latin1_vowels() {
        // Alpha.13.1 regression: "PHÒNG 02" must stay "PHÒNG 02" (NEVER misdecoded as TCVN3 "PHềNG 02"!)
        for sample in ["PHÒNG 02", "PHÒNG KHO", "TÒA NHÀ", "MÁI KÍNH", "HÀNH LANG", "KẾT", "MÓNG", "VÒM"] {
            let res = normalize_cad_text(sample);
            assert_eq!(res.plain_text, sample, "Must preserve uppercase Unicode '{sample}'");
            assert_eq!(res.detected_encoding, "unicode", "sample={sample}");
        }
        // Mixed-case TCVN3 like "bÕp" (lowercase ASCII + uppercase TCVN3 codepoint) must still decode!
        let tcvn_bep = normalize_cad_text("bÕp");
        assert_eq!(tcvn_bep.detected_encoding, "tcvn3");
        assert_eq!(tcvn_bep.plain_text, "bếp");
    }
}
