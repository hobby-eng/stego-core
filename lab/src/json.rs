//! One JSON object per line, written by hand: the tool's reports are flat and few, so a
//! serializer would be a dependency for nothing.

use std::fmt::Write as _;

/// A JSON object being built, field by field.
#[derive(Default)]
pub struct Object {
    text: String,
}

impl Object {
    /// Adds `key` with `value` already in JSON form.
    pub fn raw(mut self, key: &str, value: &str) -> Self {
        let comma = if self.text.is_empty() { "" } else { "," };
        let _ = write!(self.text, "{comma}{}:{value}", string(key));
        self
    }

    /// Adds a string.
    pub fn text(self, key: &str, value: &str) -> Self {
        self.raw(key, &string(value))
    }

    /// Adds a whole number.
    pub fn int(self, key: &str, value: impl Into<i128>) -> Self {
        self.raw(key, &value.into().to_string())
    }

    /// Adds a number; one that is not finite is `null`.
    pub fn num(self, key: &str, value: f64) -> Self {
        self.raw(key, &number(value))
    }

    /// The object's text.
    pub fn finish(self) -> String {
        format!("{{{}}}", self.text)
    }
}

/// A number in JSON form; NaN and infinities are `null`.
pub fn number(value: f64) -> String {
    if value.is_finite() {
        format!("{value}")
    } else {
        "null".to_owned()
    }
}

/// A list of numbers in JSON form.
pub fn numbers<T: Copy>(values: &[T], form: impl Fn(T) -> String) -> String {
    let items: Vec<String> = values.iter().map(|&v| form(v)).collect();
    format!("[{}]", items.join(","))
}

/// A string in JSON form, with the characters JSON requires escaped.
pub fn string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_escapes_its_strings_and_writes_null_for_what_is_not_a_number() {
        let line = Object::default()
            .text("a\"b", "c\\d\n")
            .int("n", -3_i64)
            .num("x", f64::NAN)
            .raw("l", &numbers(&[1.5, 2.0], number))
            .finish();
        assert_eq!(line, r#"{"a\"b":"c\\d\u000a","n":-3,"x":null,"l":[1.5,2]}"#);
    }
}
