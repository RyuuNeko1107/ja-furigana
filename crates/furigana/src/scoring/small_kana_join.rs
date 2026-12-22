//! 小書き仮名で始まる token を直前の token に結合する post-pass。
//!
//! Lindera は 「きゅん」 を き / ゅん、 「てぃさん」 を て / ぃさん のように小書き仮名の手前で
//! 切ることがある。 小書き仮名 (ゃゅょぁぃぅぇぉゎ) は直前の仮名と 1 拍を作るので、 token が
//! 分かれると TTS 記号列で accent 句の境界が入り (レ'ンキ/ュン')、 読みも 「キゅん」 のように
//! 文字種が混ざる。 byte 隣接する直前 token へ結合して、 1 拍を 1 token に戻す。
//!
//! 直前の token がかな (ひらがな / カタカナ) で終わる時だけ結合する (記号・顔文字・漢字の ruby は割らない)。
//! 促音 (っ / ッ) は 1 拍として独立して読めるので対象外。 どちらかの token が accent 句
//! (辞書の bracket) を持つ時は触らない。

use crate::scoring::analyze::Token;
use crate::scoring::postpass::ReadingPostPass;

/// ひらがなの小書き仮名 (促音を除く)。 カタカナの小書き (悪ィ / 染岡ァ) は原文の字種のまま出す扱いが
/// 既存の期待値なので対象外。
fn is_small_kana(c: char) -> bool {
    matches!(
        c,
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ'
    )
}

/// 語を作る文字 (漢字・かな・長音符)。 記号や顔文字を含む token は結合しない。
fn is_word_char(c: char) -> bool {
    crate::kana::is_hiragana_char(c)
        || crate::kana::is_katakana_char(c)
        || c == 'ー'
        || crate::char_class::is_kanji_char(c)
}

/// 小書き仮名で始まる token を直前の token に結合する。
pub struct SmallKanaJoinPass;

impl ReadingPostPass for SmallKanaJoinPass {
    fn apply(&self, tokens: &mut Vec<Token>) {
        let mut i = 1;
        while i < tokens.len() {
            let joinable = {
                let (prev, cur) = (&tokens[i - 1], &tokens[i]);
                cur.surface.chars().next().is_some_and(is_small_kana)
                    && prev.range.end == cur.range.start
                    && prev.accent_phrases.is_empty()
                    && cur.accent_phrases.is_empty()
                    && prev.surface.chars().all(is_word_char)
                    && prev.surface.chars().next_back().is_some_and(|c| {
                        crate::kana::is_hiragana_char(c) || crate::kana::is_katakana_char(c)
                    })
            };
            if joinable {
                let cur = tokens.remove(i);
                let prev = &mut tokens[i - 1];
                prev.surface.push_str(&cur.surface);
                prev.reading.push_str(&cur.reading);
                prev.range.end = cur.range.end;
                prev.ambiguous = false;
                prev.alternatives.clear();
            } else {
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(surface: &str, reading: &str, start: usize) -> Token {
        Token {
            surface: surface.to_string(),
            reading: reading.to_string(),
            range: start..start + surface.len(),
            accent_phrases: Vec::new(),
            ambiguous: false,
            alternatives: Vec::new(),
            why: None,
            band: 50,
            is_name: false,
        }
    }

    #[test]
    fn joins_small_kana_to_previous_token() {
        let mut t = vec![tok("き", "キ", 0), tok("ゅん", "ゅん", 3)];
        SmallKanaJoinPass.apply(&mut t);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].surface, "きゅん");
        assert_eq!(t[0].reading, "キゅん");
        assert_eq!(t[0].range, 0..9);
    }

    #[test]
    fn keeps_sokuon_and_non_adjacent_tokens() {
        let mut t = vec![tok("あ", "ア", 0), tok("っと", "ット", 3)];
        SmallKanaJoinPass.apply(&mut t);
        assert_eq!(t.len(), 2);
        let mut t = vec![tok("き", "キ", 0), tok("ゅん", "ゅん", 6)];
        SmallKanaJoinPass.apply(&mut t);
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn keeps_small_kana_after_kanji_or_symbol() {
        let mut t = vec![tok("長", "ちょう", 0), tok("ぇ", "ぇ", 3)];
        SmallKanaJoinPass.apply(&mut t);
        assert_eq!(t.len(), 2);
        let mut t = vec![tok("~", "~", 0), tok("ぃ", "ぃ", 1)];
        SmallKanaJoinPass.apply(&mut t);
        assert_eq!(t.len(), 2);
    }
}
