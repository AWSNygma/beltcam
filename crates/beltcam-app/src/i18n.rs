//! UI text in English, Traditional Chinese and Japanese (GORDIX Studio's three languages).
//!
//! `t(lang, key)` returns the text for a key. Missing translations fall back to English, and
//! unknown keys return the key itself so they are easy to spot.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    En,
    Zh,
    Ja,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Zh, Lang::Ja];
    pub fn label(self) -> &'static str {
        match self {
            Lang::En => "EN",
            Lang::Zh => "中文",
            Lang::Ja => "日本語",
        }
    }
    /// Language from a system locale string like "ja-JP" (GORDIX Studio's default is Japanese
    /// for unknown locales; beltcam defaults to English).
    pub fn from_locale(locale: &str) -> Lang {
        let l = locale.to_ascii_lowercase();
        if l.starts_with("ja") {
            Lang::Ja
        } else if l.starts_with("zh") {
            Lang::Zh
        } else {
            Lang::En
        }
    }
}

/// (key, en, zh, ja)
/// One translation table: (key, en, zh, ja). Each page keeps its own table in its module.
pub type Table = &'static [(&'static str, &'static str, &'static str, &'static str)];

/// Shared UI text (top bar, common buttons, table page).
const TEXT: Table = &[
    ("app.title", "beltcam", "beltcam", "beltcam"),
    (
        "app.unofficial",
        "Unofficial. Not made or supported by Cubiio.",
        "非官方工具，非 Cubiio 製作或支援。",
        "非公式ツールです。Cubiio の製品・サポート対象ではありません。",
    ),
    ("tab.cut", "Cut", "切割", "切削・切断"),
    ("tab.draw", "Draw", "繪圖", "描画・彫刻"),
    ("tab.vcarve", "V-Carve", "V 雕刻", "Vカービング"),
    ("tab.adjust", "Adjust G-code", "Gcode 調整", "Gコード調整"),
    ("tab.params", "Feeds & speeds", "參數指南", "加工条件"),
    ("tab.table", "Table", "桌長配置", "テーブル設定"),
    ("theme.dark", "Dark", "深色", "ダーク"),
    ("theme.light", "Light", "淺色", "ライト"),
    ("common.open", "Open…", "開啟…", "開く…"),
    ("common.save", "Save…", "儲存…", "保存…"),
    ("common.reset", "Reset", "重設", "リセット"),
    ("common.no_file", "No file loaded", "尚未載入檔案", "ファイル未読み込み"),
    (
        "common.coming",
        "This tool is being ported. It arrives in milestone 1.",
        "此工具移植中，將於第一階段完成。",
        "このツールは移植中です（マイルストーン1で対応）。",
    ),
    ("preview.fit", "Fit", "全覽", "全体表示"),
    ("preview.hint", "Drag to pan, scroll to zoom", "拖曳平移，滾輪縮放", "ドラッグで移動、スクロールでズーム"),
    ("table.heading", "Table configurator", "桌長配置產生器", "テーブル寸法設定"),
    (
        "table.help",
        "Measure the distances between the four corner anchor posts (N, S, W, E) and the diagonal D from the top-left to the bottom-right post. Save as table.cfg on the machine's microSD card.",
        "量測四個角柱之間的距離（N、S、W、E）以及左上到右下的對角線 D，存成 table.cfg 放入機器的 microSD 卡。",
        "四隅のアンカー間の距離（N・S・W・E）と左上から右下への対角線 D を測り、table.cfg としてマシンの microSD カードに保存します。",
    ),
    ("table.select", "Table", "桌號", "テーブル"),
    ("table.side_n", "Side N (top)", "側邊 N（上）", "辺 N（上）"),
    ("table.side_s", "Side S (bottom)", "側邊 S（下）", "辺 S（下）"),
    ("table.side_w", "Side W (left)", "側邊 W（左）", "辺 W（左）"),
    ("table.side_e", "Side E (right)", "側邊 E（右）", "辺 E（右）"),
    ("table.diag", "Diagonal D", "對角線 D", "対角線 D"),
    ("table.scale_x", "Scale X", "比例 X", "スケール X"),
    ("table.scale_y", "Scale Y", "比例 Y", "スケール Y"),
    ("table.work_area", "Working area", "加工範圍", "加工範囲"),
    ("table.load", "Load table.cfg…", "讀取 table.cfg…", "table.cfg を読み込む…"),
    ("table.save", "Save table.cfg…", "下載 table.cfg…", "table.cfg を保存…"),
    ("table.defaults", "Restore defaults", "恢復預設", "初期値に戻す"),
    ("table.list", "All tables", "TABLE 數據列表", "テーブル一覧"),
    ("diag.none", "No problems found.", "未發現問題。", "問題は見つかりませんでした。"),
];

/// All tables searched by [`t`].
const TABLES: &[Table] = &[
    TEXT,
    crate::job::TEXT,
    crate::pages::cut::TEXT,
    crate::pages::draw::TEXT,
    crate::pages::vcarve::TEXT,
    crate::pages::adjust::TEXT,
    crate::pages::params::TEXT,
];

pub fn t(lang: Lang, key: &str) -> &str {
    match TABLES.iter().flat_map(|t| t.iter()).find(|(k, ..)| *k == key) {
        Some((_, en, zh, ja)) => match lang {
            Lang::En => en,
            Lang::Zh if !zh.is_empty() => zh,
            Lang::Ja if !ja.is_empty() => ja,
            _ => en,
        },
        None => key,
    }
}

/// Every non-ASCII character used in the UI text, for building the bundled CJK font subset.
#[allow(dead_code)]
pub fn all_text() -> String {
    TABLES.iter().flat_map(|t| t.iter()).flat_map(|(_, en, zh, ja)| [*en, *zh, *ja]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_unique_and_complete() {
        let mut keys: Vec<_> = TABLES.iter().flat_map(|t| t.iter()).map(|(k, ..)| *k).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(n, keys.len(), "duplicate i18n key");
        for (k, en, zh, ja) in TABLES.iter().flat_map(|t| t.iter()) {
            assert!(!en.is_empty() && !zh.is_empty() && !ja.is_empty(), "{k} missing a translation");
        }
        assert_eq!(t(Lang::Ja, "tab.cut"), "切削・切断");
        assert_eq!(t(Lang::En, "nope"), "nope");
    }
}
