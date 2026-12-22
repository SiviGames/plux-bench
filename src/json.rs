//! A minimal JSON writer: enough for the data block inside the report.

/// Appends a JSON string literal. `<`, `>` and `&` are escaped too, so the
/// result can be placed inside a `<script>` element.
pub fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Appends a number, or `null` for a missing or non-finite one. Rounds to
/// about five significant digits to keep hour-long reports small.
pub fn number(out: &mut String, v: Option<f64>) {
    let Some(v) = v.filter(|v| v.is_finite()) else {
        out.push_str("null");
        return;
    };
    let a = v.abs();
    let digits = if a >= 1000.0 {
        0
    } else if a >= 10.0 {
        2
    } else {
        4
    };
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    out.push_str(if s == "-0" { "0" } else { s });
}

/// Appends a time in seconds with a precision of 10 ms, however long the recording is.
pub fn seconds(out: &mut String, t: f64) {
    out.push_str(&format!("{t:.2}"));
}

/// Appends `[a,b,c]`, writing each item with `f`.
pub fn array<T>(
    out: &mut String,
    items: impl IntoIterator<Item = T>,
    mut f: impl FnMut(&mut String, T),
) {
    out.push('[');
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        f(out, item);
    }
    out.push(']');
}

/// Writes one `{...}` object field by field.
pub struct Object<'a> {
    out: &'a mut String,
    first: bool,
}

impl<'a> Object<'a> {
    pub fn new(out: &'a mut String) -> Self {
        out.push('{');
        Object { out, first: true }
    }

    /// Writes the key and hands back the buffer for the value.
    pub fn key(&mut self, k: &str) -> &mut String {
        if !self.first {
            self.out.push(',');
        }
        self.first = false;
        string(self.out, k);
        self.out.push(':');
        self.out
    }

    pub fn str(&mut self, k: &str, v: &str) -> &mut Self {
        string(self.key(k), v);
        self
    }

    pub fn num(&mut self, k: &str, v: impl Into<Option<f64>>) -> &mut Self {
        number(self.key(k), v.into());
        self
    }

    pub fn bool(&mut self, k: &str, v: bool) -> &mut Self {
        self.key(k).push_str(if v { "true" } else { "false" });
        self
    }

    pub fn end(self) {
        self.out.push('}');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(v: f64) -> String {
        let mut s = String::new();
        number(&mut s, Some(v));
        s
    }

    #[test]
    fn strings_cannot_close_the_script_element() {
        let mut s = String::new();
        string(&mut s, "</script><!-- \"q\" \\ \u{1} \u{2028} Привіт");
        assert_eq!(
            s,
            "\"\\u003c/script\\u003e\\u003c!-- \\\"q\\\" \\\\ \\u0001 \\u2028 Привіт\""
        );
    }

    #[test]
    fn numbers_are_compact_and_valid() {
        assert_eq!(num(0.0), "0");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(1.5), "1.5");
        assert_eq!(num(100.0), "100");
        assert_eq!(num(12.3456), "12.35");
        assert_eq!(num(1200.0), "1200");
        assert_eq!(num(123456789.7), "123456790");
        assert_eq!(num(f64::NAN), "null");
        let mut s = String::new();
        number(&mut s, None);
        assert_eq!(s, "null");
    }

    #[test]
    fn objects_and_arrays_nest() {
        let mut s = String::new();
        let mut o = Object::new(&mut s);
        o.str("a", "b").num("n", 1.0).bool("t", true);
        array(o.key("l"), [1.0, 2.0], |o, v| number(o, Some(v)));
        o.end();
        assert_eq!(s, r#"{"a":"b","n":1,"t":true,"l":[1,2]}"#);
    }
}
