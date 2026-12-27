//! 0.1.0 stable 用 dict format (新 format) の struct 定義 + Deserialize。
//!
//! 詳細仕様: `docs/PROPOSALS/scoring-engine.md` §3 dict format
//!
//! ## 構造
//!
//! - [`Entry`] — `[entries]` 内の各 entry 値、 untagged enum で 3 形式併存
//!   (省略形 `String` / inline `EntryDetail` / expanded sub-table も同 struct)
//! - [`EntryDetail`] — 完全形 entry の本体 (default reading + match block 配列)
//! - [`MatchBlock`] — `[[entries."x".match]]` の 1 要素 (conditions + reading)
//! - [`MatchCondition`] — matcher 条件 (literal + char_type、 **品詞 不採用**)
//! - [`CharType`] — 文字種列挙
//! - [`KanjiBlock`] — `[[kanji]]` first-class candidate generator
//! - [`EntriesData`] / [`KanjiData`] — 各 TOML file 全体の wrapper
//!
//! ## 既存 alpha era format との関係
//!
//! 既存 [`crate::rules::context::ContextRule`] / `ContextMatch` は alpha era 仕様、
//! 0.1.0 stable で本 format に置き換わる。 既存 ContextMatch にあった
//! `prev_pos` / `next_pos` (品詞) は **採用しない** (Lindera 撤廃路線)、
//! `prev_ends` / `prev_month` / `next_starts_any` / `next_digit` / `next2_starts`
//! 等の拡張 matcher は migration 時に entry 化や別 logic で吸収する。
//!
//! ## bracket forward compat (0.1.0 から、 0.2.0 で活用)
//!
//! reading 内の bracket `[` `]` `/` (intonation 用) は本 format の Deserialize
//! 段では受け入れる、 lib 側は別途 strip して reading 部分のみ使用する
//! (詳細は scoring/special.rs で実装予定)。

use serde::Deserialize;
#[cfg(test)]
use std::collections::HashMap;

/// `[entries]` 内の各 entry 値。 untagged enum で省略形 / 完全形を併存。
///
/// ## 例
///
/// 省略形:
/// ```toml
/// [entries]
/// "魔理沙" = "マリサ"
/// ```
///
/// inline 完全形:
/// ```toml
/// [entries]
/// "上手" = { reading = "ジョウズ", match = [
///   { next_eq = "から", reading = "カミテ" },
/// ]}
/// ```
///
/// expanded 完全形 (sub-table、 多 match block 時に推奨):
/// ```toml
/// [entries."上手"]
/// reading = "ジョウズ"
///
/// [[entries."上手".match]]
/// next_eq = "から"
/// reading = "カミテ"
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Entry {
    /// 省略形 — string 1 つ (= default reading のみ、 match block なし)
    Simple(Box<str>),
    /// 完全形 — default reading + match block 配列。 大半の entry は Simple なので Box にして
    /// enum 全体を小さく保つ (2026-09-24 メモリ削減: 1 件あたりの slot が Detailed の大きさに引きずられていた)
    Detailed(Box<EntryDetail>),
}

impl Entry {
    /// この entry の default reading を返す。
    #[must_use]
    pub fn default_reading(&self) -> &str {
        match self {
            Entry::Simple(s) => s.as_ref(),
            Entry::Detailed(d) => d.reading.as_str(),
        }
    }

    /// この entry の match blocks を返す (省略形は空)。
    #[must_use]
    pub fn matches(&self) -> &[MatchBlock] {
        match self {
            Entry::Simple(_) => &[],
            Entry::Detailed(d) => &d.matches,
        }
    }

    /// この entry の代替読み候補を返す (省略形は空)。
    #[must_use]
    pub fn alternatives(&self) -> &[Alternative] {
        match self {
            Entry::Simple(_) => &[],
            Entry::Detailed(d) => &d.alt,
        }
    }
}

/// 完全形 entry の本体。 default reading (必須) + match block 配列 (空可) + alt 候補 (空可)。
///
/// `reading` field は必須、 不在は parse error。 全 match block が miss した場合の
/// fallback としてもこの reading が使われる。
#[derive(Debug, Clone, Deserialize)]
pub struct EntryDetail {
    /// 全 match miss 時の default reading (必須)
    pub reading: String,
    /// 文脈 match block (TOML 順、 第一 hit 採用、 全 miss なら default 採用)
    #[serde(default, rename = "match")]
    pub matches: Vec<MatchBlock>,
    /// 代替読み候補 (ADR-0004)。消費側が ML 等で選択する用途。
    #[serde(default)]
    pub alt: Vec<Alternative>,
}

/// `[[entries."x".match]]` 配列の 1 要素。 matcher conditions + match 時の reading。
///
/// 同 block 内の condition は **AND** (全条件 hit で match 成立)、
/// 複数 block は TOML 順で **第一 hit** 採用。
#[derive(Debug, Clone, Deserialize)]
pub struct MatchBlock {
    /// match 時の reading
    pub reading: String,
    /// matcher conditions (flatten で MatchCondition の field を inline 受け付け)
    #[serde(flatten)]
    pub condition: MatchCondition,
}

/// matcher 条件。 literal (exact / prefix / suffix) + char_type + 述語 のみ、
/// 品詞 (Lindera POS) は **採用しない**。
///
/// 全 field が `None` / 空配列 / `false` (= 条件なし) の場合は無条件 match
/// (= default 等価)。
///
/// ## vocabulary (proposal §3.3)
///
/// | 軸 | prev 側 | next 側 | next-after-next |
/// |---|---|---|---|
/// | literal exact | `prev_eq` | `next_eq` | — |
/// | literal exact いずれか | `prev_eq_any` | `next_eq_any` | — |
/// | literal suffix | `prev_ends_any` | — | — |
/// | literal prefix | — | `next_starts` / `next_starts_any` | `next2_starts_any` |
/// | 文字種 | `prev_char_type` | `next_char_type` | — |
/// | 述語 | `prev_month` | `next_digit` | — |
/// | 文スコープ | `input_contains_any` (= 入力文全体の部分一致、 位置非依存) |||
/// | 文スコープの修飾 | `word_boundary` (= 長い語の一部は数えない) |||
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MatchCondition {
    // ─── literal 完全一致 ───
    /// 直前 token の surface 完全一致
    #[serde(default)]
    pub prev_eq: Option<String>,
    /// 直前 token の surface がいずれかに一致
    #[serde(default)]
    pub prev_eq_any: Vec<String>,
    /// 直後 token の surface 完全一致
    #[serde(default)]
    pub next_eq: Option<String>,
    /// 直後 token の surface がいずれかに一致
    #[serde(default)]
    pub next_eq_any: Vec<String>,

    // ─── literal suffix / prefix ───
    /// 直前 token の surface 末尾がいずれかに一致 (= ends_with any of)
    #[serde(default)]
    pub prev_ends_any: Vec<String>,
    /// 直後 token の surface 先頭が指定文字列に一致 (= starts_with)
    #[serde(default)]
    pub next_starts: Option<String>,
    /// 直後 token の surface 先頭がいずれかに一致 (= starts_with any of)
    #[serde(default)]
    pub next_starts_any: Vec<String>,
    /// 「直後の更に直後」 (= idx+2) の token surface 先頭がいずれかに一致。
    /// 「人気が無い」 → idx+1=「が」、 idx+2=「無」 のような 1 飛ばし参照用。
    #[serde(default)]
    pub next2_starts_any: Vec<String>,

    // ─── 文字種一致 ───
    /// 直前文字 (= 直前 token の末尾文字) の文字種一致
    #[serde(default)]
    pub prev_char_type: Option<CharType>,
    /// 直後文字 (= 直後 token の先頭文字) の文字種一致
    #[serde(default)]
    pub next_char_type: Option<CharType>,

    // ─── 述語 (boolean predicate) ───
    /// 直前 token の surface が月名 (`一月` 〜 `十二月` / `1月` 〜 `12月` /
    /// 全角数字含む) で終わるか
    #[serde(default)]
    pub prev_month: bool,
    /// 直後 token の surface が数字 (半角 / 全角) で始まるか
    #[serde(default)]
    pub next_digit: bool,

    // ─── 文スコープ (sentence-wide) ───
    /// **入力文全体** のどこかに、 指定文字列のいずれかが部分一致で含まれるか
    /// (= 隣接 token では届かない話題語による分岐用。 ADR-0010)。
    ///
    /// 隣接 condition (`prev_*` / `next_*`) と違い位置を問わないため、 誤爆しやすい。
    /// 一般語と衝突する surface (= 「平和」 のような日常語) には使わないこと。
    ///
    /// 判定対象は解析中の入力文全体 (= caller が [`crate::scoring::matcher::MatchContext`]
    /// の `full_input` に渡した文字列)。 `full_input` が無い場合は no match。
    #[serde(default)]
    pub input_contains_any: Vec<String>,
    /// `input_contains_any` の語を、 長い語の一部としては数えない。
    ///
    /// 語の端がカタカナ / 漢字の時、 隣に同じ文字種が続いていれば不一致
    /// (「ロン」 は 「メロン」 に、 「立直」 は 「独立直後」 に当たらない)。 ただし
    /// 続きが同じ一覧の語だけで切り分けられる時は一致 (「リーチツモ」)。
    /// 端がひらがな / 数字 / 記号の側は調べない。 単独では条件にならない。
    #[serde(default)]
    pub word_boundary: bool,
}

impl MatchCondition {
    /// 条件を人が読める短い文字列にする (例: `next_eq=から` / `prev_eq_any=[段, 階段]`)。
    /// 条件が空なら空文字列。 `analyze` の `why` と、 採用しなかった読みの `sense` に使う。
    #[must_use]
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let one = |k: &str, v: &Option<String>, parts: &mut Vec<String>| {
            if let Some(v) = v {
                parts.push(format!("{k}={v}"));
            }
        };
        let many = |k: &str, v: &[String], parts: &mut Vec<String>| {
            if !v.is_empty() {
                parts.push(format!("{k}=[{}]", v.join(", ")));
            }
        };
        one("prev_eq", &self.prev_eq, &mut parts);
        many("prev_eq_any", &self.prev_eq_any, &mut parts);
        one("next_eq", &self.next_eq, &mut parts);
        many("next_eq_any", &self.next_eq_any, &mut parts);
        many("prev_ends_any", &self.prev_ends_any, &mut parts);
        one("next_starts", &self.next_starts, &mut parts);
        many("next_starts_any", &self.next_starts_any, &mut parts);
        many("next2_starts_any", &self.next2_starts_any, &mut parts);
        if let Some(c) = &self.prev_char_type {
            parts.push(format!("prev_char_type={c:?}"));
        }
        if let Some(c) = &self.next_char_type {
            parts.push(format!("next_char_type={c:?}"));
        }
        if self.prev_month {
            parts.push("prev_month".to_string());
        }
        if self.next_digit {
            parts.push("next_digit".to_string());
        }
        many("input_contains_any", &self.input_contains_any, &mut parts);
        if self.word_boundary {
            parts.push("word_boundary".to_string());
        }
        parts.join(" & ")
    }
}

/// 代替読み候補 (ADR-0004)。同形異音語の曖昧解決用。
///
/// ## 例
///
/// ```toml
/// [[entries."上手".alt]]
/// reading = "カミテ"
/// sense = "stage-left"
/// weight = 30
/// next_eq = "から"
/// ```
#[derive(Debug, Clone, Deserialize)]
pub struct Alternative {
    /// 代替読み
    pub reading: String,
    /// 意味ラベル (消費側が ML に渡すヒント)
    #[serde(default)]
    pub sense: Option<String>,
    /// 相対頻度 (0–100、 default reading は暗黙 100)
    #[serde(default = "default_weight")]
    pub weight: u8,
    /// 文脈条件 (条件 hit 時のみこの alt を候補に含める。空 = 無条件)
    #[serde(flatten)]
    pub condition: MatchCondition,
}

fn default_weight() -> u8 {
    50
}

// 文字種列挙は crate::char_class に集約 (定義 + 分類 + range 表)。
// dict format の値型として従来 path でも参照できるよう re-export を維持。
pub use crate::char_class::CharType;

/// `[[kanji]]` block — 単漢字 first-class candidate generator。
///
/// 各単漢字に default reading + 文脈 match を持つ。 alpha era の `core/single/`
/// (= 旧 `single_overrides::SingleOverrides`、 alpha.15 で削除済) を統合した形。
///
/// ## 例
///
/// ```toml
/// [[kanji]]
/// char = "生"
/// default = "セイ"
///
/// [[kanji.match]]
/// next_eq = "じる"
/// reading = "ショウ"
///
/// [[kanji.match]]
/// next_char_type = "ひらがな"
/// reading = "ナマ"
/// ```
///
/// `char` field は単漢字 1 文字、 `default` field は必須。
/// `match` block の文法は entry inline match と完全同一。
#[derive(Debug, Clone, Deserialize)]
pub struct KanjiBlock {
    /// 対象漢字 (1 文字、 [`Self::validate`] で確認可能)
    pub char: String,
    /// 全 match miss 時の default reading (必須)
    pub default: String,
    /// 文脈 match (= entry inline match と同 vocabulary)
    #[serde(default, rename = "match")]
    pub matches: Vec<MatchBlock>,
    /// 代替読み候補 (ADR-0004)
    #[serde(default)]
    pub alt: Vec<Alternative>,
}

impl KanjiBlock {
    /// `char` field が単漢字 1 文字であることを確認する。
    ///
    /// `Ok(())` なら valid、 `Err(message)` なら invalid (1 文字でない / 空 / 漢字でない)。
    /// caller (loader) 側で deserialize 後に呼ぶことで、 validate.py 相当の check ができる。
    pub fn validate(&self) -> Result<(), String> {
        let chars: Vec<char> = self.char.chars().collect();
        if chars.is_empty() {
            return Err("kanji block: char field is empty".to_string());
        }
        if chars.len() != 1 {
            return Err(format!(
                "kanji block: char must be single character, got {:?} ({} chars)",
                self.char,
                chars.len()
            ));
        }
        // 注: 「漢字」 の判定は別 module (kana::has_kanji 等) でやる方針、
        // ここでは文字数のみ check (後で kana::is_kanji 等で拡張可能)
        Ok(())
    }
}

// ─── バイナリキャッシュ ([`crate::tablecache`]) ─────────────────────────────────

fn write_opt_str(w: &mut crate::tablecache::Writer, v: &Option<String>) {
    match v {
        Some(s) => {
            w.u8(1);
            w.str(s);
        }
        None => w.u8(0),
    }
}

fn read_opt_str(r: &mut crate::tablecache::Reader) -> Option<Option<String>> {
    match r.u8()? {
        0 => Some(None),
        1 => Some(Some(r.str()?.to_string())),
        _ => None,
    }
}

fn write_strs(w: &mut crate::tablecache::Writer, v: &[String]) {
    w.u32(u32::try_from(v.len()).unwrap_or(u32::MAX));
    for s in v {
        w.str(s);
    }
}

fn read_strs(r: &mut crate::tablecache::Reader) -> Option<Vec<String>> {
    let n = r.u32()? as usize;
    // 1 件は最低 4 byte (長さ) 使うので、 残りバイト数を超える件数は壊れている
    r.check_items(n, 4)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(r.str()?.to_string());
    }
    Some(out)
}

fn write_char_type(w: &mut crate::tablecache::Writer, v: Option<CharType>) {
    w.u8(match v {
        None => 0,
        Some(CharType::Kanji) => 1,
        Some(CharType::Hiragana) => 2,
        Some(CharType::Katakana) => 3,
        Some(CharType::Alphanumeric) => 4,
        Some(CharType::Symbol) => 5,
    });
}

fn read_char_type(r: &mut crate::tablecache::Reader) -> Option<Option<CharType>> {
    Some(match r.u8()? {
        0 => None,
        1 => Some(CharType::Kanji),
        2 => Some(CharType::Hiragana),
        3 => Some(CharType::Katakana),
        4 => Some(CharType::Alphanumeric),
        5 => Some(CharType::Symbol),
        _ => return None,
    })
}

impl MatchCondition {
    pub(crate) fn write_to(&self, w: &mut crate::tablecache::Writer) {
        write_opt_str(w, &self.prev_eq);
        write_strs(w, &self.prev_eq_any);
        write_opt_str(w, &self.next_eq);
        write_strs(w, &self.next_eq_any);
        write_strs(w, &self.prev_ends_any);
        write_opt_str(w, &self.next_starts);
        write_strs(w, &self.next_starts_any);
        write_strs(w, &self.next2_starts_any);
        write_char_type(w, self.prev_char_type);
        write_char_type(w, self.next_char_type);
        w.u8(u8::from(self.prev_month));
        w.u8(u8::from(self.next_digit));
        write_strs(w, &self.input_contains_any);
        w.u8(u8::from(self.word_boundary));
    }

    pub(crate) fn read_from(r: &mut crate::tablecache::Reader) -> Option<Self> {
        let prev_eq = read_opt_str(r)?;
        let prev_eq_any = read_strs(r)?;
        let next_eq = read_opt_str(r)?;
        let next_eq_any = read_strs(r)?;
        let prev_ends_any = read_strs(r)?;
        let next_starts = read_opt_str(r)?;
        let next_starts_any = read_strs(r)?;
        let next2_starts_any = read_strs(r)?;
        let prev_char_type = read_char_type(r)?;
        let next_char_type = read_char_type(r)?;
        let prev_month = r.u8()? != 0;
        let next_digit = r.u8()? != 0;
        let input_contains_any = read_strs(r)?;
        let word_boundary = r.u8()? != 0;
        Some(Self {
            prev_eq,
            prev_eq_any,
            next_eq,
            next_eq_any,
            prev_ends_any,
            next_starts,
            next_starts_any,
            next2_starts_any,
            prev_char_type,
            next_char_type,
            prev_month,
            next_digit,
            input_contains_any,
            word_boundary,
        })
    }
}

impl MatchBlock {
    fn write_to(&self, w: &mut crate::tablecache::Writer) {
        w.str(&self.reading);
        self.condition.write_to(w);
    }

    fn read_from(r: &mut crate::tablecache::Reader) -> Option<Self> {
        Some(Self {
            reading: r.str()?.to_string(),
            condition: MatchCondition::read_from(r)?,
        })
    }
}

impl Alternative {
    fn write_to(&self, w: &mut crate::tablecache::Writer) {
        w.str(&self.reading);
        write_opt_str(w, &self.sense);
        w.u8(self.weight);
        self.condition.write_to(w);
    }

    fn read_from(r: &mut crate::tablecache::Reader) -> Option<Self> {
        Some(Self {
            reading: r.str()?.to_string(),
            sense: read_opt_str(r)?,
            weight: r.u8()?,
            condition: MatchCondition::read_from(r)?,
        })
    }
}

fn write_matches(w: &mut crate::tablecache::Writer, v: &[MatchBlock]) {
    w.u32(u32::try_from(v.len()).unwrap_or(u32::MAX));
    for m in v {
        m.write_to(w);
    }
}

fn read_matches(r: &mut crate::tablecache::Reader) -> Option<Vec<MatchBlock>> {
    let n = r.u32()? as usize;
    r.check_items(n, 8)?;
    (0..n).map(|_| MatchBlock::read_from(r)).collect()
}

fn write_alts(w: &mut crate::tablecache::Writer, v: &[Alternative]) {
    w.u32(u32::try_from(v.len()).unwrap_or(u32::MAX));
    for a in v {
        a.write_to(w);
    }
}

fn read_alts(r: &mut crate::tablecache::Reader) -> Option<Vec<Alternative>> {
    let n = r.u32()? as usize;
    r.check_items(n, 8)?;
    (0..n).map(|_| Alternative::read_from(r)).collect()
}

impl Entry {
    pub(crate) fn write_to(&self, w: &mut crate::tablecache::Writer) {
        match self {
            Entry::Simple(s) => {
                w.u8(0);
                w.str(s);
            }
            Entry::Detailed(d) => {
                w.u8(1);
                w.str(&d.reading);
                write_matches(w, &d.matches);
                write_alts(w, &d.alt);
            }
        }
    }

    pub(crate) fn read_from(r: &mut crate::tablecache::Reader) -> Option<Self> {
        match r.u8()? {
            0 => Some(Entry::Simple(r.str()?.into())),
            1 => Some(Entry::Detailed(Box::new(EntryDetail {
                reading: r.str()?.to_string(),
                matches: read_matches(r)?,
                alt: read_alts(r)?,
            }))),
            _ => None,
        }
    }
}

impl KanjiBlock {
    pub(crate) fn write_to(&self, w: &mut crate::tablecache::Writer) {
        w.str(&self.char);
        w.str(&self.default);
        write_matches(w, &self.matches);
        write_alts(w, &self.alt);
    }

    pub(crate) fn read_from(r: &mut crate::tablecache::Reader) -> Option<Self> {
        Some(Self {
            char: r.str()?.to_string(),
            default: r.str()?.to_string(),
            matches: read_matches(r)?,
            alt: read_alts(r)?,
        })
    }
}

/// `[entries]` block 全体 (= surface → Entry の HashMap)
///
/// TOML 上の `[entries]` table を deserialize する。
#[cfg(test)]
#[derive(Debug, Clone, Default, Deserialize)]
pub struct EntriesData {
    /// surface → Entry mapping
    #[serde(default)]
    pub entries: HashMap<String, Entry>,
}

/// `[[kanji]]` block 全体 (= 配列で複数 KanjiBlock)
///
/// TOML 上の `[[kanji]]` array of tables を deserialize する。
#[cfg(test)]
#[derive(Debug, Clone, Default, Deserialize)]
pub struct KanjiData {
    /// kanji block 配列
    #[serde(default, rename = "kanji")]
    pub blocks: Vec<KanjiBlock>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // ─── Entry (untagged enum) deserialize ───────────────────────────────────

    #[test]
    fn entry_simple_form_deserializes_as_string() {
        let toml_str = r#"
            [entries]
            "魔理沙" = "マリサ"
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        let entry = data.entries.get("魔理沙").unwrap();
        assert!(matches!(entry, Entry::Simple(_)));
        assert_eq!(entry.default_reading(), "マリサ");
        assert!(entry.matches().is_empty());
    }

    #[test]
    fn entry_inline_form_deserializes_as_detailed() {
        let toml_str = r#"
            [entries]
            "上手" = { reading = "ジョウズ", match = [
              { next_eq = "から", reading = "カミテ" }
            ]}
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        let entry = data.entries.get("上手").unwrap();
        assert!(matches!(entry, Entry::Detailed(_)));
        assert_eq!(entry.default_reading(), "ジョウズ");
        assert_eq!(entry.matches().len(), 1);
        assert_eq!(entry.matches()[0].reading, "カミテ");
        assert_eq!(
            entry.matches()[0].condition.next_eq.as_deref(),
            Some("から")
        );
    }

    #[test]
    fn entry_expanded_form_with_subtable() {
        let toml_str = r#"
            [entries."上手"]
            reading = "ジョウズ"

            [[entries."上手".match]]
            next_eq = "から"
            reading = "カミテ"

            [[entries."上手".match]]
            prev_eq = "下"
            reading = "シタテ"
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        let entry = data.entries.get("上手").unwrap();
        assert_eq!(entry.default_reading(), "ジョウズ");
        assert_eq!(entry.matches().len(), 2);
        assert_eq!(entry.matches()[0].reading, "カミテ");
        assert_eq!(entry.matches()[1].condition.prev_eq.as_deref(), Some("下"));
    }

    #[test]
    fn entry_simple_and_detailed_can_coexist() {
        let toml_str = r#"
            [entries]
            "魔理沙" = "マリサ"

            [entries."上手"]
            reading = "ジョウズ"

            [[entries."上手".match]]
            next_eq = "から"
            reading = "カミテ"
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        assert_eq!(data.entries.len(), 2);
        assert_eq!(
            data.entries.get("魔理沙").unwrap().default_reading(),
            "マリサ"
        );
        assert_eq!(
            data.entries.get("上手").unwrap().default_reading(),
            "ジョウズ"
        );
    }

    // ─── MatchCondition fields ───────────────────────────────────────────────

    #[test]
    fn match_condition_all_fields_deserialize() {
        let toml_str = r#"
            [[match]]
            prev_eq = "前"
            prev_eq_any = ["a", "b"]
            next_eq = "後"
            next_eq_any = ["x", "y"]
            prev_char_type = "漢字"
            next_char_type = "ひらがな"
            reading = "test"
        "#;
        #[derive(Deserialize)]
        struct Wrapper {
            #[serde(rename = "match")]
            matches: Vec<MatchBlock>,
        }
        let w: Wrapper = toml::from_str(toml_str).unwrap();
        let m = &w.matches[0];
        assert_eq!(m.condition.prev_eq.as_deref(), Some("前"));
        assert_eq!(m.condition.prev_eq_any, vec!["a", "b"]);
        assert_eq!(m.condition.next_eq.as_deref(), Some("後"));
        assert_eq!(m.condition.next_eq_any, vec!["x", "y"]);
        assert_eq!(m.condition.prev_char_type, Some(CharType::Kanji));
        assert_eq!(m.condition.next_char_type, Some(CharType::Hiragana));
    }

    #[test]
    fn match_condition_all_fields_optional() {
        let toml_str = r#"
            [[match]]
            reading = "test"
        "#;
        #[derive(Deserialize)]
        struct Wrapper {
            #[serde(rename = "match")]
            matches: Vec<MatchBlock>,
        }
        let w: Wrapper = toml::from_str(toml_str).unwrap();
        let m = &w.matches[0];
        assert!(m.condition.prev_eq.is_none());
        assert!(m.condition.prev_eq_any.is_empty());
        assert!(m.condition.next_eq.is_none());
        assert!(m.condition.next_eq_any.is_empty());
        assert!(m.condition.prev_char_type.is_none());
        assert!(m.condition.next_char_type.is_none());
    }

    // ─── CharType ────────────────────────────────────────────────────────────

    #[test]
    fn char_type_all_variants_deserialize() {
        let cases = [
            ("漢字", CharType::Kanji),
            ("ひらがな", CharType::Hiragana),
            ("カタカナ", CharType::Katakana),
            ("英数", CharType::Alphanumeric),
            ("記号", CharType::Symbol),
        ];
        for (s, expected) in cases {
            let toml_str = format!(r#"value = "{}""#, s);
            #[derive(Deserialize)]
            struct Wrapper {
                value: CharType,
            }
            let w: Wrapper = toml::from_str(&toml_str).unwrap();
            assert_eq!(w.value, expected, "case: {s}");
        }
    }

    #[test]
    fn char_type_unknown_value_errors() {
        let toml_str = r#"value = "其他""#;
        #[derive(Deserialize)]
        struct Wrapper {
            #[allow(dead_code)]
            value: CharType,
        }
        let result: Result<Wrapper, _> = toml::from_str(toml_str);
        assert!(result.is_err());
    }

    // ─── KanjiBlock ──────────────────────────────────────────────────────────

    #[test]
    fn kanji_block_basic_deserializes() {
        let toml_str = r#"
            [[kanji]]
            char = "生"
            default = "セイ"

            [[kanji.match]]
            next_eq = "じる"
            reading = "ショウ"

            [[kanji.match]]
            next_char_type = "ひらがな"
            reading = "ナマ"
        "#;
        let data: KanjiData = toml::from_str(toml_str).unwrap();
        assert_eq!(data.blocks.len(), 1);
        let kanji = &data.blocks[0];
        assert_eq!(kanji.char, "生");
        assert_eq!(kanji.default, "セイ");
        assert_eq!(kanji.matches.len(), 2);
        assert_eq!(kanji.matches[0].reading, "ショウ");
        assert_eq!(kanji.matches[1].reading, "ナマ");
        assert!(kanji.validate().is_ok());
    }

    #[test]
    fn kanji_block_multiple_kanji_in_array() {
        let toml_str = r#"
            [[kanji]]
            char = "生"
            default = "セイ"

            [[kanji]]
            char = "下"
            default = "シタ"

            [[kanji.match]]
            prev_eq_any = ["階段", "段"]
            reading = "オリ"
        "#;
        let data: KanjiData = toml::from_str(toml_str).unwrap();
        assert_eq!(data.blocks.len(), 2);
        assert_eq!(data.blocks[0].char, "生");
        assert_eq!(data.blocks[1].char, "下");
        assert_eq!(data.blocks[1].matches.len(), 1);
    }

    #[test]
    fn kanji_block_validate_rejects_multi_char() {
        let block = KanjiBlock {
            char: "魔理沙".to_string(),
            default: "マリサ".to_string(),
            matches: vec![],
            alt: vec![],
        };
        let err = block.validate().unwrap_err();
        assert!(err.contains("single character"), "err: {err}");
    }

    #[test]
    fn kanji_block_validate_rejects_empty() {
        let block = KanjiBlock {
            char: String::new(),
            default: "".to_string(),
            matches: vec![],
            alt: vec![],
        };
        let err = block.validate().unwrap_err();
        assert!(err.contains("empty"), "err: {err}");
    }

    #[test]
    fn kanji_block_validate_accepts_single_kanji() {
        let block = KanjiBlock {
            char: "生".to_string(),
            default: "セイ".to_string(),
            matches: vec![],
            alt: vec![],
        };
        assert!(block.validate().is_ok());
    }

    // ─── EntriesData / KanjiData empty / default ─────────────────────────────

    #[test]
    fn entries_data_empty_deserializes_to_default() {
        let toml_str = "";
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        assert!(data.entries.is_empty());
    }

    #[test]
    fn kanji_data_empty_deserializes_to_default() {
        let toml_str = "";
        let data: KanjiData = toml::from_str(toml_str).unwrap();
        assert!(data.blocks.is_empty());
    }

    // ─── 完全形 entry: reading 必須 ──────────────────────────────────────────

    #[test]
    fn entry_detail_reading_field_is_required() {
        let toml_str = r#"
            [entries."上手"]
            # reading field 不在 → parse error 期待

            [[entries."上手".match]]
            next_eq = "から"
            reading = "カミテ"
        "#;
        // detail form で reading 不在は untagged enum でも 受け止められない、
        // 結果的に parse error になる (Simple は string のみ受ける、
        // Detailed は reading required)
        let result: Result<EntriesData, _> = toml::from_str(toml_str);
        assert!(
            result.is_err(),
            "expected parse error for missing reading field"
        );
    }

    // ─── bracket forward compat (0.2.0 で活用、 0.1.0 では受け入れるだけ) ──

    #[test]
    fn entry_with_bracket_in_reading_is_accepted_at_parse_time() {
        // 0.1.0 の format parser は bracket を含む reading を受け入れる、
        // strip / 無視は別 layer (scoring/special.rs 予定) で実施。
        let toml_str = r#"
            [entries]
            "上手" = "ジョ]ウズ"
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        assert_eq!(
            data.entries.get("上手").unwrap().default_reading(),
            "ジョ]ウズ"
        );
    }

    #[test]
    fn kanji_block_with_bracket_in_default_is_accepted() {
        let toml_str = r#"
            [[kanji]]
            char = "上"
            default = "ジョ]ウ"
        "#;
        let data: KanjiData = toml::from_str(toml_str).unwrap();
        assert_eq!(data.blocks[0].default, "ジョ]ウ");
    }

    // ─── Alternative (ADR-0004) ─────────────────────────────────────────────

    #[test]
    fn entry_with_alt_candidates_deserializes() {
        let toml_str = r#"
            [entries."上手"]
            reading = "ジョウズ"

            [[entries."上手".alt]]
            reading = "カミテ"
            sense = "stage-left"
            weight = 30

            [[entries."上手".alt]]
            reading = "ウワテ"
            sense = "superior"
            weight = 20
            prev_ends_any = ["より"]
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        let entry = data.entries.get("上手").unwrap();
        assert_eq!(entry.default_reading(), "ジョウズ");
        let alts = entry.alternatives();
        assert_eq!(alts.len(), 2);
        assert_eq!(alts[0].reading, "カミテ");
        assert_eq!(alts[0].sense.as_deref(), Some("stage-left"));
        assert_eq!(alts[0].weight, 30);
        assert_eq!(alts[1].reading, "ウワテ");
        assert_eq!(alts[1].weight, 20);
        assert_eq!(alts[1].condition.prev_ends_any, vec!["より"]);
    }

    #[test]
    fn entry_without_alt_has_empty_alternatives() {
        let toml_str = r#"
            [entries]
            "猫" = "ネコ"
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        assert!(data.entries.get("猫").unwrap().alternatives().is_empty());
    }

    #[test]
    fn alt_default_weight_is_50() {
        let toml_str = r#"
            [entries."橋"]
            reading = "ハシ"

            [[entries."橋".alt]]
            reading = "キョウ"
        "#;
        let data: EntriesData = toml::from_str(toml_str).unwrap();
        let alts = data.entries.get("橋").unwrap().alternatives();
        assert_eq!(alts[0].weight, 50);
        assert!(alts[0].sense.is_none());
    }

    #[test]
    fn kanji_block_with_alt_deserializes() {
        let toml_str = r#"
            [[kanji]]
            char = "生"
            default = "セイ"

            [[kanji.alt]]
            reading = "ナマ"
            sense = "raw"
            weight = 40

            [[kanji.alt]]
            reading = "イ"
            sense = "live"
            weight = 20
        "#;
        let data: KanjiData = toml::from_str(toml_str).unwrap();
        let block = &data.blocks[0];
        assert_eq!(block.alt.len(), 2);
        assert_eq!(block.alt[0].reading, "ナマ");
        assert_eq!(block.alt[1].reading, "イ");
    }
}
