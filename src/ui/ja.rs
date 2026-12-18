//! Japanese headings with English subtitles: window captions, dialog group headings and property-grid categories
//! show their Japanese name large with the English name in small type under it or beside it, the way Japanese
//! editions of 1990s editing software put them. Only headings with a Japanese name below change; everything else,
//! and every heading when no Japanese font could be loaded (`fonts::install`), stays English.
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(test))]
static AVAILABLE: AtomicBool = AtomicBool::new(false);

// Tests run in parallel, each with its own context: one that installed the fonts must not change the layout of the
// others (as `fonts::installed`).
#[cfg(test)]
thread_local! {
    static AVAILABLE: AtomicBool = const { AtomicBool::new(false) };
}

/// A Japanese font was loaded, so Japanese headings can be drawn.
#[cfg(not(test))]
pub fn available() -> bool {
    AVAILABLE.load(Ordering::Relaxed)
}

#[cfg(test)]
pub fn available() -> bool {
    AVAILABLE.with(|a| a.load(Ordering::Relaxed))
}

pub(super) fn set_available(on: bool) {
    #[cfg(not(test))]
    AVAILABLE.store(on, Ordering::Relaxed);
    #[cfg(test)]
    AVAILABLE.with(|a| a.store(on, Ordering::Relaxed));
}

/// The menu bar's names (File, Edit…), as Japanese Windows writes them; the access key follows in brackets.
pub fn menu(en: &str) -> Option<&'static str> {
    if !available() {
        return None;
    }
    MENUS.iter().find(|(e, _)| *e == en).map(|(_, j)| *j)
}

/// What a tab row (dialog pages, docked windows) adds for its English line under the Japanese.
pub fn tab_extra_h() -> f32 {
    if available() { 10.0 } else { 0.0 }
}

/// What the menu bar row adds for its English line under the Japanese.
pub fn menu_extra_h() -> f32 {
    if available() { 10.0 } else { 0.0 }
}

const MENUS: &[(&str, &str)] = &[
    ("File", "ファイル"),
    ("Edit", "編集"),
    ("View", "表示"),
    ("Insert", "挿入"),
    ("Tools", "ツール"),
    ("Options", "オプション"),
    ("Help", "ヘルプ"),
];

/// The Japanese for an English heading, when it has one. A heading of the form "Name: detail" (an FX window's
/// "Video Event FX: Clip 3") is matched on "Name" and keeps its detail.
pub fn heading(en: &str) -> Option<String> {
    if available() { translate(en) } else { None }
}

fn translate(en: &str) -> Option<String> {
    if let Some(ja) = lookup(en) {
        return Some(ja.to_owned());
    }
    if let Some((head, rest)) = en.split_once(": ").or_else(|| en.split_once(" - ")) {
        return lookup(head).map(|ja| format!("{ja}: {rest}"));
    }
    // "Track Motion (Track 1)"
    let (head, rest) = en.split_once(" (")?;
    lookup(head).map(|ja| format!("{ja} ({rest}"))
}

fn lookup(en: &str) -> Option<&'static str> {
    TABLE.iter().find(|(e, _)| *e == en).map(|(_, j)| *j)
}

/// English heading, Japanese. Katakana compounds are spaced as the Japanese editions of Windows space them.
const TABLE: &[(&str, &str)] = &[
    // Dialogs and tool windows.
    ("About Milan Pro", "バージョン情報"),
    ("Archive Project", "プロジェクトのアーカイブ"),
    ("Audio Transition", "オーディオ トランジション"),
    ("Batch Render", "バッチ レンダリング"),
    ("Clean Project Media", "プロジェクト メディアのクリーンアップ"),
    ("Clean Up Prerendered Video", "プリレンダリング済みビデオのクリーンアップ"),
    ("Command Palette", "コマンド パレット"),
    ("Command Properties", "コマンドのプロパティ"),
    ("Create Subclip", "サブクリップの作成"),
    ("Custom Settings", "カスタム設定"),
    ("Customize Keyboard", "キーボードのカスタマイズ"),
    ("Customize Toolbar", "ツール バーのカスタマイズ"),
    ("Customize Timeline Toolbar", "タイムライン ツール バーのカスタマイズ"),
    ("Delete Take", "テイクの削除"),
    ("Detect Scenes", "シーンの検出"),
    ("Diagnostic Report", "診断レポート"),
    ("Edit Visible Button Set (Audio Tracks)", "表示ボタンの編集 (オーディオ トラック)"),
    ("Edit Visible Button Set (Video Tracks)", "表示ボタンの編集 (ビデオ トラック)"),
    ("Expand to Multiple Tracks", "複数のトラックに展開"),
    ("Export Subtitles", "字幕のエクスポート"),
    ("Extract Audio from CD", "CD からオーディオを抽出"),
    ("File Format Properties", "ファイル形式のプロパティ"),
    ("FX Automation", "FX オートメーション"),
    ("Insert Subtitles from File", "ファイルから字幕を挿入"),
    ("Keyboard Shortcuts", "キーボード ショートカット"),
    ("Media Already in Project", "既にプロジェクトにあるメディア"),
    ("Media Offline", "メディア オフライン"),
    ("Milan Pro Update", "Milan Pro の更新"),
    ("Open Project", "プロジェクトを開く"),
    ("Open Still Image Sequence", "静止画シーケンスを開く"),
    ("Organize Layouts", "レイアウトの整理"),
    ("Pack Properties", "パックのプロパティ"),
    ("Paste Repeat", "繰り返し貼り付け"),
    ("Preferences", "環境設定"),
    ("Project Properties", "プロジェクトのプロパティ"),
    ("Properties", "プロパティ"),
    ("Recorded Files", "録音したファイル"),
    ("Recover Projects", "プロジェクトの回復"),
    ("Remove Assignable FX", "割り当て可能な FX の削除"),
    ("Remove Pack", "パックの削除"),
    ("Rename", "名前の変更"),
    ("Render", "レンダリング"),
    ("Render Audio Tracks", "オーディオ トラックのレンダリング"),
    ("Render Queue", "レンダリング キュー"),
    ("Render to New Track", "新規トラックにレンダリング"),
    ("Resize", "サイズ変更"),
    ("Roll Back", "ロールバック"),
    ("Save Layout As", "名前を付けてレイアウトを保存"),
    ("Save Version", "バージョンの保存"),
    ("Selectively Paste Event Attributes", "イベント属性の選択的貼り付け"),
    ("Selectively Prerender Video", "ビデオの選択的プリレンダリング"),
    ("Set Default Track Properties", "既定のトラック プロパティの設定"),
    ("Slideshow Creator", "スライドショーの作成"),
    ("Take Chooser", "テイクの選択"),
    ("Track Motion", "トラック モーション"),
    ("Parent Track Motion", "親トラック モーション"),
    ("Event Pan/Crop", "イベント パン/クロップ"),
    ("Unfinished Features", "未完成の機能"),
    ("Video Scopes Settings", "ビデオ スコープの設定"),
    // Docked windows, when they float in a window of their own.
    ("Audio Master FX", "オーディオ マスター FX"),
    ("Color Grading", "カラー グレーディング"),
    ("Compositors", "コンポジター"),
    ("Dashboard", "ダッシュボード"),
    ("Device Explorer", "デバイス エクスプローラ"),
    ("Edit Details", "詳細の編集"),
    ("Explorer", "エクスプローラ"),
    ("Loudness Meters", "ラウドネス メーター"),
    ("Master Bus", "マスター バス"),
    ("Media Generator", "メディア ジェネレータ"),
    ("Mixing Console", "ミキシング コンソール"),
    ("Overlays", "オーバーレイ"),
    ("Plug-In Manager", "プラグイン マネージャ"),
    ("Project Media", "プロジェクト メディア"),
    ("Project Notes", "プロジェクト ノート"),
    ("Text to Speech", "テキスト読み上げ"),
    ("Transitions", "トランジション"),
    ("Trimmer", "トリマー"),
    ("Video FX", "ビデオ FX"),
    ("Video Output FX", "ビデオ出力 FX"),
    ("Video Preview", "ビデオ プレビュー"),
    ("Video Scopes", "ビデオ スコープ"),
    ("Video Event FX", "ビデオ イベント FX"),
    ("Audio Event FX", "オーディオ イベント FX"),
    ("Video Track FX", "ビデオ トラック FX"),
    ("Audio Track FX", "オーディオ トラック FX"),
    ("Video Media Generators", "ビデオ メディア ジェネレータ"),
    // Tabs (dialog pages).
    ("Video", "ビデオ"),
    ("Audio", "オーディオ"),
    ("Ruler", "ルーラー"),
    ("Summary", "概要"),
    ("Audio CD", "オーディオ CD"),
    ("Advanced", "詳細設定"),
    ("Pictures", "画像"),
    ("Settings", "設定"),
    ("Project", "プロジェクト"),
    ("Video Event", "ビデオ イベント"),
    ("Audio Event", "オーディオ イベント"),
    ("Media", "メディア"),
    ("General", "全般"),
    ("Preview Device", "プレビュー デバイス"),
    ("Audio Device", "オーディオ デバイス"),
    ("VST Effects", "VST エフェクト"),
    ("Editing", "編集"),
    ("Display", "表示"),
    ("CD Settings", "CD 設定"),
    ("Sync", "同期"),
    ("External Control & Automation", "外部コントロールとオートメーション"),
    ("File I/O", "ファイル入出力"),
    ("Deprecated Features", "廃止された機能"),
    ("Update", "更新"),
    // Group headings.
    ("Credits", "クレジット"),
    ("Details", "詳細"),
    ("Duration", "長さ"),
    ("Envelope Colors", "エンベロープの色"),
    ("Level and fades", "レベルとフェード"),
    ("Placement", "配置"),
    ("Recent projects", "最近使ったプロジェクト"),
    ("Slideshow Placement", "スライドショーの配置"),
    ("Snap Colors", "スナップの色"),
    ("Start", "開始"),
    ("Switches", "スイッチ"),
    ("Time", "時間"),
    ("Track Colors", "トラックの色"),
    // Property-grid categories (Pan/Crop, Track Motion).
    ("Position", "位置"),
    ("Rotation", "回転"),
    ("Source", "ソース"),
    ("Mask", "マスク"),
    ("Mask path", "マスク パス"),
    ("Orientation", "方向"),
    ("2D Shadow", "2D シャドウ"),
    ("2D Glow", "2D グロー"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_translate_and_keep_detail() {
        assert_eq!(translate("Project Properties").as_deref(), Some("プロジェクトのプロパティ"));
        assert_eq!(translate("Video Event FX: Clip 3").as_deref(), Some("ビデオ イベント FX: Clip 3"));
        assert_eq!(translate("File Format Properties - a.mp4").as_deref(), Some("ファイル形式のプロパティ: a.mp4"));
        assert_eq!(translate("Track Motion (Track 1)").as_deref(), Some("トラック モーション (Track 1)"));
        assert_eq!(translate("No Such Window"), None);
        let mut seen = std::collections::HashSet::new();
        assert!(TABLE.iter().all(|(e, _)| seen.insert(*e)), "an English heading is listed twice");
    }
}
