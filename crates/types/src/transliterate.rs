//! Small, dependency-free romanization used by metadata matching and local
//! cross-script search. Covers common non-Latin scripts (Arabic, Cyrillic,
//! Greek, Hiragana/Katakana) plus Latin diacritics; unknown characters are
//! dropped rather than guessed.

/// Romanize a title to lowercase ASCII-ish text, dropping unknown characters.
/// Callers normalize the result with [`crate::normalize_name`] before
/// comparing. Matching/search keys should use [`romanize_checked`] so a lossy
/// result from a mixed script is never mistaken for a complete key.
pub fn romanize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if is_separator(ch) {
            out.push(' ');
        } else if let Some(mapped) = map_char(ch) {
            out.push_str(mapped);
        }
    }
    out
}

/// Romanize only when every alphabetic character in the input is covered by
/// the mapper. Returns `None` for a mixed/unsupported script (for example
/// `進撃の巨人`, whose kana would otherwise collapse to `no` after the kanji
/// were dropped) so no lossy key is persisted or used for equality matching.
pub fn romanize_checked(input: &str) -> Option<String> {
    let mut out = String::with_capacity(input.len());
    for ch in input.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if is_separator(ch) {
            out.push(' ');
        } else if let Some(mapped) = map_char(ch) {
            out.push_str(mapped);
        } else if ch.is_alphabetic() {
            return None;
        }
    }
    Some(out)
}

fn is_separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '-' | '_' | '.' | ':' | '/' | '\'' | '"')
}

/// Whether a string contains at least one character from a non-Latin script
/// this module actually romanizes (Arabic, Cyrillic, Greek, kana). Latin
/// Extended Additional letters (e.g. Vietnamese `ộ`) are not treated as
/// non-Latin, so they are never dropped into a bogus comparison key.
pub fn has_non_latin_script(input: &str) -> bool {
    input.chars().any(|ch| {
        ch.is_alphabetic()
            && (('\u{0370}'..='\u{03FF}').contains(&ch)
                || ('\u{0400}'..='\u{04FF}').contains(&ch)
                || ('\u{0600}'..='\u{06FF}').contains(&ch)
                || ('\u{3040}'..='\u{30FF}').contains(&ch))
    })
}

fn map_char(ch: char) -> Option<&'static str> {
    if let Some(v) = latin_diacritic(ch) {
        return Some(v);
    }
    if let Some(v) = arabic(ch) {
        return Some(v);
    }
    if let Some(v) = cyrillic(ch) {
        return Some(v);
    }
    if let Some(v) = greek(ch) {
        return Some(v);
    }
    if let Some(v) = kana(ch) {
        return Some(v);
    }
    None
}

fn latin_diacritic(ch: char) -> Option<&'static str> {
    Some(match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ğ' | 'ĝ' | 'ġ' | 'ģ' => "g",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ť' | 'ţ' | 'ŧ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

fn arabic(ch: char) -> Option<&'static str> {
    Some(match ch {
        'ا' | 'أ' | 'إ' | 'آ' | 'ٱ' => "a",
        'ب' => "b",
        'ت' => "t",
        'ث' => "th",
        'ج' => "j",
        'ح' => "h",
        'خ' => "kh",
        'د' => "d",
        'ذ' => "dh",
        'ر' => "r",
        'ز' => "z",
        'س' => "s",
        'ش' => "sh",
        'ص' => "s",
        'ض' => "d",
        'ط' => "t",
        'ظ' => "z",
        'ع' => "a",
        'غ' => "gh",
        'ف' => "f",
        'ق' => "q",
        'ك' => "k",
        'ل' => "l",
        'م' => "m",
        'ن' => "n",
        'ه' => "h",
        'و' => "w",
        'ي' => "y",
        'ى' => "a",
        'ة' => "a",
        'ء' => "",
        'ؤ' => "w",
        'ئ' => "y",
        'ـ' => "",
        '\u{064B}'..='\u{065F}' => "",
        _ => return None,
    })
}

fn cyrillic(ch: char) -> Option<&'static str> {
    Some(match ch {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'д' => "d",
        'е' | 'ё' => "e",
        'ж' => "zh",
        'з' => "z",
        'и' | 'й' => "i",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' | 'ь' => "",
        'ы' => "y",
        'э' => "e",
        'ю' => "yu",
        'я' => "ya",
        'і' => "i",
        'ї' => "yi",
        'є' => "ye",
        'ґ' => "g",
        'ў' => "u",
        _ => return None,
    })
}

fn greek(ch: char) -> Option<&'static str> {
    Some(match ch {
        'α' => "a",
        'β' => "v",
        'γ' => "g",
        'δ' => "d",
        'ε' => "e",
        'ζ' => "z",
        'η' => "i",
        'θ' => "th",
        'ι' => "i",
        'κ' => "k",
        'λ' => "l",
        'μ' => "m",
        'ν' => "n",
        'ξ' => "x",
        'ο' => "o",
        'π' => "p",
        'ρ' => "r",
        'σ' | 'ς' => "s",
        'τ' => "t",
        'υ' => "y",
        'φ' => "f",
        'χ' => "ch",
        'ψ' => "ps",
        'ω' => "o",
        'ά' => "a",
        'έ' => "e",
        'ή' | 'ί' => "i",
        'ό' | 'ώ' => "o",
        'ύ' | 'ϋ' | 'ΰ' => "y",
        'ϊ' | 'ΐ' => "i",
        _ => return None,
    })
}

fn kana(ch: char) -> Option<&'static str> {
    Some(match ch {
        'あ' | 'ア' | 'ぁ' | 'ァ' => "a",
        'い' | 'イ' | 'ぃ' | 'ィ' => "i",
        'う' | 'ウ' | 'ぅ' | 'ゥ' => "u",
        'え' | 'エ' | 'ぇ' | 'ェ' => "e",
        'お' | 'オ' | 'ぉ' | 'ォ' => "o",
        'か' | 'カ' => "ka",
        'き' | 'キ' => "ki",
        'く' | 'ク' => "ku",
        'け' | 'ケ' => "ke",
        'こ' | 'コ' => "ko",
        'さ' | 'サ' => "sa",
        'し' | 'シ' => "shi",
        'す' | 'ス' => "su",
        'せ' | 'セ' => "se",
        'そ' | 'ソ' => "so",
        'た' | 'タ' => "ta",
        'ち' | 'チ' => "chi",
        'つ' | 'ツ' => "tsu",
        'て' | 'テ' => "te",
        'と' | 'ト' => "to",
        'な' | 'ナ' => "na",
        'に' | 'ニ' => "ni",
        'ぬ' | 'ヌ' => "nu",
        'ね' | 'ネ' => "ne",
        'の' | 'ノ' => "no",
        'は' | 'ハ' => "ha",
        'ひ' | 'ヒ' => "hi",
        'ふ' | 'フ' => "fu",
        'へ' | 'ヘ' => "he",
        'ほ' | 'ホ' => "ho",
        'ま' | 'マ' => "ma",
        'み' | 'ミ' => "mi",
        'む' | 'ム' => "mu",
        'め' | 'メ' => "me",
        'も' | 'モ' => "mo",
        'や' | 'ヤ' => "ya",
        'ゆ' | 'ユ' => "yu",
        'よ' | 'ヨ' => "yo",
        'ら' | 'ラ' => "ra",
        'り' | 'リ' => "ri",
        'る' | 'ル' => "ru",
        'れ' | 'レ' => "re",
        'ろ' | 'ロ' => "ro",
        'わ' | 'ワ' => "wa",
        'を' | 'ヲ' => "o",
        'ん' | 'ン' => "n",
        'が' | 'ガ' => "ga",
        'ぎ' | 'ギ' => "gi",
        'ぐ' | 'グ' => "gu",
        'げ' | 'ゲ' => "ge",
        'ご' | 'ゴ' => "go",
        'ざ' | 'ザ' => "za",
        'じ' | 'ジ' => "ji",
        'ず' | 'ズ' => "zu",
        'ぜ' | 'ゼ' => "ze",
        'ぞ' | 'ゾ' => "zo",
        'だ' | 'ダ' => "da",
        'ぢ' | 'ヂ' => "ji",
        'づ' | 'ヅ' => "zu",
        'で' | 'デ' => "de",
        'ど' | 'ド' => "do",
        'ば' | 'バ' => "ba",
        'び' | 'ビ' => "bi",
        'ぶ' | 'ブ' => "bu",
        'べ' | 'ベ' => "be",
        'ぼ' | 'ボ' => "bo",
        'ぱ' | 'パ' => "pa",
        'ぴ' | 'ピ' => "pi",
        'ぷ' | 'プ' => "pu",
        'ぺ' | 'ペ' => "pe",
        'ぽ' | 'ポ' => "po",
        'っ' | 'ッ' => "",
        'ー' => "",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn romanizes_common_scripts() {
        assert_eq!(romanize("Москва"), "moskva");
        assert_eq!(romanize("Σοφία"), "sofia");
        assert_eq!(romanize("サクラ"), "sakura");
        assert_eq!(romanize("Élite"), "elite");
        assert!(has_non_latin_script("Москва"));
        assert!(has_non_latin_script("サクラ"));
        assert!(!has_non_latin_script("Élite"));
        assert!(
            !has_non_latin_script("Bộ phim"),
            "Latin Extended Additional is not silently dropped as non-Latin"
        );
    }

    #[test]
    fn checked_romanization_rejects_partial_script_coverage() {
        assert_eq!(romanize_checked("Москва").as_deref(), Some("moskva"));
        assert_eq!(romanize_checked("サクラ").as_deref(), Some("sakura"));
        assert_eq!(romanize_checked("Élite").as_deref(), Some("elite"));
        assert_eq!(
            romanize_checked("進撃の巨人"),
            None,
            "unmapped kanji must not leave a partial kana-only key"
        );
        assert_eq!(romanize_checked("Attack on Titan 進撃の巨人"), None);
        assert_eq!(
            romanize_checked("ספר"),
            None,
            "unsupported script fails safe"
        );
    }
}
