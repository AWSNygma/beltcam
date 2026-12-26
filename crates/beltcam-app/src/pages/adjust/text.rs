//! UI text of the Adjust page and the translated tab warnings.

use beltcam_core::Diagnostic;

use crate::i18n::{self, Lang, t};

/// (key, en, zh, ja). Texts are Gcodetrans.html's where it has them.
pub const TEXT: i18n::Table = &[
    ("adjust.title", "Gcode Adjuster", "Gcode 即時調整", "Gコード調整"),
    (
        "adjust.help",
        "Open any G-code file to check it against the table and the machine limits, then scale, move, rotate, re-layer or add tabs.",
        "開啟任何 G-code 檔案，即可對照桌面範圍與機器限制進行檢查，並可縮放、移動、旋轉、重新分層或加上橋位。",
        "任意のGコードファイルを開くと、テーブル範囲とマシンの制限でチェックできます。拡大・縮小、移動、回転、層の再分割、タブの追加も行えます。",
    ),
    ("adjust.sec_file", "1. File Upload", "1. 檔案上傳", "1. ファイルの読み込み"),
    ("adjust.open", "Choose G-code File", "選擇 G-code 檔案", "Gコードファイルを選択"),
    ("adjust.file", "File", "檔名", "ファイル"),
    (
        "adjust.metric",
        "G-code converted to metric (G21)",
        "Gcode已轉換為公制(G21)",
        "Gコードをメートル法 (G21) に変換しました",
    ),
    ("adjust.detected", "Detected in the file", "檔案偵測結果", "ファイルから検出"),
    ("adjust.det_depth", "Ori. Depth (mm)", "原加工總深度 (mm)", "元の加工深さ (mm)"),
    ("adjust.det_step", "Depth per layer (mm)", "每層深度 (mm)", "1層の深さ (mm)"),
    ("adjust.det_layers", "Layers Count", "切削層數", "切削層数"),
    ("adjust.det_feed", "XY Feedrate (mm/min)", "XY 走速(mm/min)", "XY送り速度 (mm/min)"),
    ("adjust.det_zfeed", "Z Feedrate (mm/min)", "Z 軸下刀速(mm/min)", "Z軸送り速度 (mm/min)"),
    ("adjust.det_bounds", "XYZ Bounds", "XYZ 邊界", "XYZ範囲"),
    ("adjust.det_time", "Est. Time", "預估時間", "推定時間"),
    ("adjust.file_checks", "Checks on the loaded file", "已載入檔案的檢查", "読み込んだファイルのチェック"),
    ("adjust.sec_params", "2. Parameters (Fixed Z/F)", "2. 參數調整", "2. パラメーター（Z/F固定）"),
    ("adjust.scale", "Scale (XY Only)", "縮放比例 (僅 XY)", "拡大・縮小（XYのみ）"),
    ("adjust.separate_y", "Separate Y scale", "Y 軸獨立縮放", "Y を個別に拡大・縮小"),
    ("adjust.scale_x", "Scale X", "縮放比例 X", "拡大・縮小 X"),
    ("adjust.scale_y", "Scale Y", "縮放比例 Y", "拡大・縮小 Y"),
    (
        "adjust.scale_y_note",
        "A different Y scale writes arcs as straight segments.",
        "X、Y 比例不同時，圓弧會輸出為直線段。",
        "X と Y の倍率が異なる場合、円弧は直線で出力されます。",
    ),
    ("adjust.offset_x", "X Offset (mm)", "X 偏移 (mm)", "Xオフセット (mm)"),
    ("adjust.offset_y", "Y Offset (mm)", "Y 偏移 (mm)", "Yオフセット (mm)"),
    ("adjust.rotation", "Rotation (Z-Axis)", "旋轉角度 (Z軸中心)", "回転（Z軸中心）"),
    ("adjust.resolution", "Resolution (Min XY mm)", "解析度 (最小 XY 位移 mm)", "解像度（XY最小移動量 mm）"),
    ("adjust.center", "Auto Center", "自動置中", "自動で中央に配置"),
    (
        "adjust.center_note",
        "The offsets are set so the centre of the cut is at X0 Y0.",
        "自動設定偏移，使加工路徑中心位於 X0 Y0。",
        "加工経路の中心が X0 Y0 になるようにオフセットを設定します。",
    ),
    (
        "adjust.sec_advanced",
        "3. Advanced Options (Cut only)",
        "3. 進階選項 (僅切割路徑)",
        "3. 詳細設定（切削経路のみ）",
    ),
    ("adjust.depth_on", "Change Depth", "深度調整", "加工深さを変更"),
    ("adjust.depth_target", "New Depth (mm)", "目標加工總深度 (mm)", "変更後の加工深さ (mm)"),
    ("adjust.depth_layers", "Layers Count", "切削層數 (層數)", "切削層数"),
    (
        "adjust.depth_none",
        "No cutting depth was found in this file, so the depth cannot be changed.",
        "此檔案未偵測到加工深度，無法調整深度。",
        "このファイルには加工深さが見つからないため、深さを変更できません。",
    ),
    ("adjust.feed_on", "Change Feedrate(F)", "走速調整(F)", "送り速度 (F) を変更"),
    ("adjust.feed_xy", "XY Feedrate (mm/min)", "XY 走速(mm/min)", "XY送り速度 (mm/min)"),
    ("adjust.feed_z", "Z Feedrate (mm/min)", "Z 軸下刀速(mm/min)", "Z軸送り速度 (mm/min)"),
    ("adjust.retract_on", "Change Retract Height", "抬刀高度調整 (Z > 0)", "退避高さを変更"),
    ("adjust.retract", "New Retract Height (0.1~5 mm)", "新抬刀高度 (0.1~5 mm)", "変更後の退避高さ (0.1～5 mm)"),
    ("adjust.tabs_on", "Auto Tabs", "自動橋位", "タブを自動配置"),
    ("adjust.tab_width", "Tab Width (3~8 mm)", "橋位寬度 (3~8 mm)", "タブ幅 (3～8 mm)"),
    ("adjust.tab_height", "Tab Height (2~6 mm)", "橋位高度 (2~6 mm)", "タブ高さ (2～6 mm)"),
    (
        "adjust.tab_hint",
        "Tabs are spread evenly per contour: <=200mm 2, 201~600mm 3, >600mm 4",
        "橋位自動均分於各輪廓：≤200mm 2個、201~600mm 3個、>600mm 4個",
        "各輪郭にタブを均等配置：200 mm以下は2個、201～600 mmは3個、600 mm超は4個",
    ),
    ("adjust.flatten", "Write arcs as straight lines (G1)", "將圓弧輸出為直線段 (G1)", "円弧を直線 (G1) で出力"),
    ("adjust.arc_tol", "Arc tolerance (mm)", "圓弧誤差 (mm)", "円弧の許容誤差 (mm)"),
    ("adjust.sec_image", "4. Reference Image (Optional)", "4. 參考底圖 (選填)", "4. 参照画像（任意）"),
    ("adjust.image_open", "Choose Reference Image", "選擇參考圖片", "参照画像を選択"),
    ("adjust.image_width", "Image Width (mm)", "圖片實際寬度 (mm)", "画像の実寸幅 (mm)"),
    ("adjust.image_opacity", "Opacity", "不透明度", "不透明度"),
    ("adjust.image_remove", "Remove image", "移除圖片", "画像を削除"),
    (
        "adjust.image_note",
        "Shown under the toolpath, centred on X0 Y0. It is not saved in the G-code.",
        "顯示於加工路徑下方，中心位於 X0 Y0，不會寫入 G-code。",
        "加工経路の下に X0 Y0 を中心として表示されます。Gコードには保存されません。",
    ),
    ("adjust.image_failed", "Could not open the image", "無法開啟圖片", "画像を開けません"),
    ("adjust.sec_check", "Table check", "桌面範圍檢查", "テーブル範囲チェック"),
    ("adjust.tool", "Bit diameter (mm)", "刀徑 (mm)", "ビット直径 (mm)"),
    (
        "adjust.tool_note",
        "Cutting moves must keep the whole bit inside the working area. Use 0 for laser or pen files.",
        "切削移動時整支刀具須保持在加工範圍內。雷射或筆繪檔案請設為 0。",
        "切削中はビット全体が加工範囲内に収まる必要があります。レーザーやペンのファイルでは 0 にしてください。",
    ),
    ("adjust.update", "Update", "更新預覽", "プレビューを更新"),
    (
        "adjust.update_note",
        "Large file: press Update after changing settings.",
        "檔案較大：變更設定後請按更新預覽。",
        "大きなファイルです。設定を変更したら「プレビューを更新」を押してください。",
    ),
    (
        "adjust.nothing",
        "Open a G-code file to check or adjust it.",
        "請開啟 G-code 檔案以檢查或調整。",
        "チェックまたは調整するGコードファイルを開いてください。",
    ),
    ("adjust.output", "Adjusted file", "調整後的檔案", "調整後のファイル"),
    ("adjust.save", "Download Processed G-code", "下載修改後G-code", "編集後のGコードをダウンロード"),
    ("adjust.offsets", "Offsets used", "使用的偏移", "使用したオフセット"),
    ("adjust.tabs_added", "Tabs added", "已加橋位", "追加したタブ"),
    ("adjust.tab_title", "⚠ Tab warnings", "⚠ 橋位警告", "⚠ タブに関する警告"),
    ("adjust.confirm_head", "Tab warnings:", "橋位有以下警告：", "タブに関する警告："),
    ("adjust.confirm_tail", "Download anyway?", "仍要下載嗎？", "このままダウンロードしますか？"),
    ("adjust.confirm_yes", "Download anyway", "仍要下載", "ダウンロードする"),
    ("adjust.confirm_no", "Cancel", "取消", "キャンセル"),
    ("adjust.contour", "Contour #", "輪廓 #", "輪郭 #"),
    (
        "adjust.tab.too_short",
        "{name}: path is only {L} mm, too short for a {W} mm tab. No tab added",
        "{name}：路徑長度僅 {L} mm，放不下橋位 (寬 {W} mm)，此輪廓未加橋位",
        "{name}：経路長が{L} mmしかなく、幅{W} mmのタブを配置できません。タブは追加されませんでした",
    ),
    (
        "adjust.tab.reduced",
        "{name}: path ({L} mm) is short, tab count reduced from {n0} to {n}",
        "{name}：路徑長度 {L} mm 偏短，橋位由 {n0} 個減為 {n} 個",
        "{name}：経路長（{L} mm）が短いため、タブ数を{n0}個から{n}個に減らしました",
    ),
    (
        "adjust.tab.too_close",
        "{name}: tabs are too close (min clear gap {gap} mm, recommended >= {min} mm)",
        "{name}：橋位間距過近，最小淨距僅 {gap} mm (建議 ≥ {min} mm)，工件強度與切削穩定性可能不足",
        "{name}：タブ同士が近すぎます（最小間隔 {gap} mm、推奨 {min} mm以上）",
    ),
    (
        "adjust.tab.too_near",
        "{name}: two tabs are only {d} mm apart in straight line (recommended >= {min} mm). Part is too small/narrow",
        "{name}：兩個橋位的直線距離僅 {d} mm (建議 ≥ {min} mm)，物件過小或過窄",
        "{name}：2つのタブ間の直線距離は{d} mmです（推奨 {min} mm以上）。パーツが小さすぎるか、幅が狭すぎます",
    ),
    (
        "adjust.tab.ratio",
        "{name}: tabs occupy {pct}% of the path, the part will be hard to remove",
        "{name}：橋位佔路徑比例達 {pct}%，工件幾乎被橋位固定，切斷後不易取下",
        "{name}：タブが経路の{pct}%を占めており、加工後にパーツを取り外しにくくなる可能性があります",
    ),
    (
        "adjust.tab.too_high",
        "{name}: tab height {H} mm >= cutting depth {D} mm, tab reaches the material surface (not cut through at all)",
        "{name}：橋位高度 {H} mm ≥ 加工深度 {D} mm，橋位已達材料表面 (底部完全未切斷)",
        "{name}：タブ高さ {H} mm が加工深さ {D} mm 以上です。タブが材料表面まで残り、タブ部分はまったく切断されません",
    ),
];

/// True for the tab warnings that need a confirmation before saving.
pub fn is_tab_warning(d: &Diagnostic) -> bool {
    d.code.starts_with("gcode.tab.")
}

/// A tab warning in the UI language, worded as GORDIX Studio words it. Unknown codes keep the
/// crate's English message.
pub fn tab_warning(lang: Lang, d: &Diagnostic) -> String {
    let arg = |k: &str| d.args.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
    let (key, vars): (&str, &[(&str, &str)]) = match d.code.as_str() {
        "gcode.tab.too_short" => ("adjust.tab.too_short", &[("L", "length"), ("W", "width")]),
        "gcode.tab.reduced" => ("adjust.tab.reduced", &[("L", "length"), ("n0", "from"), ("n", "to")]),
        "gcode.tab.too_close" => ("adjust.tab.too_close", &[("gap", "gap"), ("min", "min")]),
        "gcode.tab.too_near" => ("adjust.tab.too_near", &[("d", "distance"), ("min", "min")]),
        "gcode.tab.ratio" => ("adjust.tab.ratio", &[("pct", "percent")]),
        "gcode.tab.too_high" => ("adjust.tab.too_high", &[("H", "height"), ("D", "depth")]),
        _ => return d.message.clone(),
    };
    let name = format!("{}{} (X{} Y{})", t(lang, "adjust.contour"), arg("contour"), arg("x"), arg("y"));
    let mut s = t(lang, key).replace("{name}", &name);
    for (placeholder, arg_name) in vars {
        s = s.replace(&format!("{{{placeholder}}}"), arg(arg_name));
    }
    s
}
