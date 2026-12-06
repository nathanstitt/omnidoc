//! Visual order to reading order (Go `bidi.go`). A PDF places glyphs by
//! position, so a right-to-left word comes out reversed, and so does the
//! order of a run of right-to-left words. Each such run is reversed, and
//! each of its words.

use finl_unicode::categories::CharacterCategories;

use super::words::Word;

/// A strong right-to-left character: Hebrew, Arabic, Syriac, Thaana, N'Ko,
/// Samaritan, Mandaic, their presentation forms and the right-to-left
/// supplementary blocks.
fn is_rtl(r: char) -> bool {
    matches!(r as u32,
        0x0590..=0x05FF
        | 0x0600..=0x06FF
        | 0x0700..=0x074F
        | 0x0750..=0x077F
        | 0x0780..=0x07BF
        | 0x07C0..=0x07FF
        | 0x0800..=0x083F
        | 0x0840..=0x085F
        | 0x08A0..=0x08FF
        | 0xFB1D..=0xFDFF
        | 0xFE70..=0xFEFF
        | 0x10800..=0x10FFF
        | 0x1E800..=0x1EFFF)
}

/// A strong left-to-right character: a letter (Go `unicode.IsLetter`) that
/// is not right-to-left.
fn is_strong_ltr(r: char) -> bool {
    r.is_letter() && !is_rtl(r)
}

/// The word has a right-to-left character and no left-to-right letter.
fn word_is_rtl(w: &Word) -> bool {
    let mut saw = false;
    for r in w.text.chars() {
        if is_rtl(r) {
            saw = true;
        } else if is_strong_ltr(r) {
            return false;
        }
    }
    saw
}

/// Go `reorderWordsToLogical`: each run of right-to-left words reversed, and
/// the text of each of those words. A line with no right-to-left word is
/// not changed.
pub(crate) fn reorder_words_to_logical(mut words: Vec<Word>) -> Vec<Word> {
    let rtl: Vec<bool> = words.iter().map(word_is_rtl).collect();
    if !rtl.contains(&true) {
        return words;
    }
    for (w, &r) in words.iter_mut().zip(&rtl) {
        if r {
            w.text = w.text.chars().rev().collect();
        }
    }
    let mut i = 0;
    while i < words.len() {
        if !rtl[i] {
            i += 1;
            continue;
        }
        let end = (i..words.len()).find(|&j| !rtl[j]).unwrap_or(words.len());
        words[i..end].reverse();
        i = end;
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(texts: &[&str]) -> Vec<Word> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| Word {
                text: (*t).into(),
                x0: i as f64 * 10.0,
                x1: i as f64 * 10.0 + 8.0,
                y: 0.0,
                size: 10.0,
                ..Word::default()
            })
            .collect()
    }

    fn texts(w: &[Word]) -> Vec<&str> {
        w.iter().map(|w| w.text.as_str()).collect()
    }

    #[test]
    fn rtl_words_and_runs_are_reversed() {
        // "שלום עולם" placed right to left.
        let out = reorder_words_to_logical(words(&["םלוע", "םולש"]));
        assert_eq!(texts(&out), ["שלום", "עולם"]);
        // The geometry goes with each word.
        assert_eq!(out[0].x0, 10.0);
    }

    #[test]
    fn latin_is_not_changed() {
        let w = words(&["hello", "world"]);
        assert_eq!(reorder_words_to_logical(w.clone()), w);
    }

    #[test]
    fn latin_in_rtl_keeps_its_place() {
        let out = reorder_words_to_logical(words(&["abc", "םלוע", "םולש", "xyz"]));
        assert_eq!(texts(&out), ["abc", "שלום", "עולם", "xyz"]);
    }

    #[test]
    fn mixed_word_is_ltr() {
        assert!(!word_is_rtl(&words(&["aש"])[0]));
        assert!(word_is_rtl(&words(&["ש1"])[0]));
        assert!(!word_is_rtl(&words(&["123"])[0]));
        // A letter of any left-to-right script, not only ASCII.
        assert!(!word_is_rtl(&words(&["éש"])[0]));
    }
}
