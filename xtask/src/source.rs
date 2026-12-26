//! Declarations as the source writes them: the text a rustdoc span covers, with doc comments and
//! attributes left out and bodies cut off.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The repository's source files, read once each.
pub struct Sources {
    root: PathBuf,
    files: HashMap<String, Vec<String>>,
}

impl Sources {
    /// Reads files under `root` as spans name them.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            files: HashMap::new(),
        }
    }

    /// One source file given as text, for a test.
    #[cfg(test)]
    pub fn of(file: &str, text: &str) -> Self {
        Self {
            root: PathBuf::new(),
            files: HashMap::from([(file.to_owned(), text.lines().map(str::to_owned).collect())]),
        }
    }

    /// The text `span` covers, or `None` for a span outside the repository (a dependency's or
    /// the standard library's).
    pub fn text(&mut self, span: &Value) -> Option<String> {
        let file = span["filename"].as_str()?;
        if file.starts_with('/') || file.starts_with('<') {
            return None;
        }
        let at = |key: &str, index: usize| -> Option<usize> {
            usize::try_from(span[key][index].as_u64()?).ok()
        };
        let (first, first_col, last, last_col) = (
            at("begin", 0)?,
            at("begin", 1)?,
            at("end", 0)?,
            at("end", 1)?,
        );
        let lines = self.lines(file)?;
        let mut out = String::new();
        for number in first..=last {
            let line = lines.get(number.checked_sub(1)?)?;
            let chars: Vec<char> = line.chars().collect();
            let start = if number == first {
                first_col.saturating_sub(1)
            } else {
                0
            };
            let end = if number == last {
                last_col.saturating_sub(1).min(chars.len())
            } else {
                chars.len()
            };
            out.extend(chars.get(start..end.max(start))?);
            if number != last {
                out.push('\n');
            }
        }
        Some(out)
    }

    fn lines(&mut self, file: &str) -> Option<&Vec<String>> {
        if !self.files.contains_key(file) {
            let text = std::fs::read_to_string(self.root.join(file)).ok()?;
            self.files
                .insert(file.to_owned(), text.lines().map(str::to_owned).collect());
        }
        self.files.get(file)
    }
}

/// A declaration without its doc comments, attributes and body: everything before the first `{`
/// or `;` outside brackets, dedented.
pub fn declaration(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            !(line.starts_with("///") || line.starts_with("//!") || line.starts_with("#["))
        })
        .collect();
    let joined = kept.join("\n");
    let cut = head(&joined);
    dedent(cut.trim_end())
}

/// A field or variant on one line: comments and attributes left out, spaces collapsed, no
/// trailing comma.
pub fn one_line(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !(line.starts_with("//") || line.starts_with("#[")))
        .collect();
    let joined = kept.join(" ");
    let collapsed: Vec<&str> = joined.split_whitespace().collect();
    collapsed
        .join(" ")
        .replace("( ", "(")
        .replace(" )", ")")
        .replace(", }", " }")
        .trim_end_matches(',')
        .to_owned()
}

/// `text` up to the first `{` or `;` at depth 0 of `()`, `[]` and `<>`.
fn head(text: &str) -> &str {
    let mut depth = 0_i32;
    let mut previous = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' => depth -= 1,
            // `->` and `=>` are arrows, not brackets.
            '>' if previous != '-' && previous != '=' => depth -= 1,
            '{' | ';' if depth <= 0 => return &text[..at],
            _ => {}
        }
        previous = c;
    }
    text
}

/// `text` with the common indent of its lines after the first removed.
fn dedent(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().trim_start().to_owned();
    let rest: Vec<&str> = lines.collect();
    let indent = rest
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out = first;
    for line in rest {
        out.push('\n');
        out.push_str(
            line.get(indent.min(line.len() - line.trim_start().len())..)
                .unwrap_or(line),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{declaration, one_line};

    #[test]
    fn a_function_loses_its_body_and_docs() {
        let text = "pub fn hide(\n    covers: &[&Cover],\n) -> Result<Vec<u8>, StegoError> {\n    todo()\n}";
        assert_eq!(
            declaration(text),
            "pub fn hide(\n    covers: &[&Cover],\n) -> Result<Vec<u8>, StegoError>"
        );
    }

    #[test]
    fn a_variant_comes_on_one_line() {
        let text = "Incomplete {\n    /// Parts found.\n    found: usize,\n    needed: usize,\n}";
        assert_eq!(one_line(text), "Incomplete { found: usize, needed: usize }");
    }
}
