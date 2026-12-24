//! Lightweight text-case conversion for selected text frames.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextCaseMode {
    Upper,
    Lower,
    Title,
}

pub fn convert(text: &str, mode: TextCaseMode) -> String {
    match mode {
        TextCaseMode::Upper => text.to_uppercase(),
        TextCaseMode::Lower => text.to_lowercase(),
        TextCaseMode::Title => {
            let mut out = String::with_capacity(text.len());
            let mut word_start = true;
            for ch in text.chars() {
                if ch.is_alphabetic() {
                    if word_start {
                        out.extend(ch.to_uppercase());
                    } else {
                        out.extend(ch.to_lowercase());
                    }
                    word_start = false;
                } else {
                    out.push(ch);
                    if ch.is_whitespace() {
                        word_start = true;
                    }
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_lower_and_title_case() {
        assert_eq!(convert("Hello World", TextCaseMode::Upper), "HELLO WORLD");
        assert_eq!(convert("Hello World", TextCaseMode::Lower), "hello world");
        assert_eq!(
            convert("hello WORLD again", TextCaseMode::Title),
            "Hello World Again"
        );
        assert_eq!(
            convert("multiple  spaces\tstay", TextCaseMode::Title),
            "Multiple  Spaces\tStay"
        );
    }
}
