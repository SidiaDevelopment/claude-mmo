//! The id and the name at the top of the file of an effect, changed without touching the
//! rest: the files are laid out by hand.

use std::ops::Range;

use ids::AssetId;

/// The text with another id and another name. None if one of them is not there as it should
/// be, or no effect can be called so.
pub fn with_head(text: &str, id: AssetId, name: &str) -> Option<String> {
    if !crate::is_name(name) {
        return None;
    }
    let mut text = text.to_owned();
    for (key, value) in [("id", id.to_string()), ("name", name.to_owned())] {
        let place = value_of(&text, key)?;
        text.replace_range(place, &value);
    }
    Some(text)
}

/// Where the text is that the outermost object of a sound JSON file has under `key`, without
/// its quotes.
fn value_of(text: &str, key: &str) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let string_end = |from: usize| {
        let mut at = from + 1;
        while *bytes.get(at)? != b'"' {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }
        Some(at)
    };
    let next = |mut at: usize| {
        while bytes.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        Some(at)
    };
    let (mut at, mut depth) = (0, 0_i32);
    while at < bytes.len() {
        match bytes[at] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let end = string_end(at)?;
                let after = next(end + 1)?;
                if depth == 1 && &text[at + 1..end] == key && bytes[after] == b':' {
                    let value = next(after + 1)?;
                    let is_text = bytes[value] == b'"';
                    return is_text.then_some(value + 1..string_end(value)?);
                }
                at = end;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_id_and_the_name_change() {
        let (old, new) = (AssetId::new_random(), AssetId::new_random());
        let text = |id: AssetId, name: &str| {
            format!(
                "{{\n  \"note\": \"the \\\"name\\\": fire\",\n  \"layers\": [{{\"name\": \"id\",   \
                 \"kind\": \"light\"}}],\n  \"id\" : \"{id}\",\n  \"name\":\"{name}\"\n}}\n"
            )
        };
        let changed = with_head(&text(old, "fire"), new, "blast");
        assert_eq!(changed, Some(text(new, "blast")));
        assert_eq!(with_head(&text(old, "fire"), new, "Not a name"), None);
        assert_eq!(with_head("{\"name\": \"fire\"}", new, "blast"), None);
        assert_eq!(with_head("{\"name\": \"fi", new, "blast"), None);
    }
}
