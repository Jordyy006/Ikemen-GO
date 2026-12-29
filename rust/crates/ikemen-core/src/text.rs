//! INI/MUGEN text helpers from `src/common.go`.

/// `SectionName`: splits `[name rest]` into `("name ", "rest")`, lowercasing the name.
pub fn section_name(sec: &str) -> (String, String) {
    if sec.is_empty() || !sec.starts_with('[') {
        return (String::new(), String::new());
    }
    let trimmed = sec.split(';').next().unwrap_or("").trim();
    if !trimmed.ends_with(']') {
        return (String::new(), String::new());
    }
    let Some(close) = trimmed.find(']') else {
        return (String::new(), String::new());
    };
    let inner = &trimmed[1..close];
    match inner.find(' ') {
        Some(i) => (inner[..=i].to_lowercase(), inner[i + 1..].to_string()),
        None => (inner.to_lowercase(), String::new()),
    }
}

/// `SplitAndTrim`: splits on `sep` and trims whitespace around every piece.
pub fn split_and_trim(s: &str, sep: &str) -> Vec<String> {
    s.split(sep).map(|piece| piece.trim().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_section_headers() {
        assert_eq!(
            section_name("[Begin Action 12] ; comment"),
            ("begin ".to_string(), "Action 12".to_string())
        );
        assert_eq!(section_name("[Def]"), ("def".to_string(), String::new()));
        assert_eq!(section_name("key=value"), (String::new(), String::new()));
        assert_eq!(split_and_trim(" 1 , 2 ,3 ", ","), vec!["1", "2", "3"]);
    }
}
