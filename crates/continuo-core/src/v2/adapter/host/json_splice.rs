//! Preserve native JSON spelling outside the managed pointer. The structured codec has
//! already validated both documents. Use serde's token boundaries, including for escaped
//! keys and nested values, and check the edit against the codec's expected document.
use crate::{
    v2::{adapter::transforms::structured, contract::Code},
    Result,
};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::Value;

fn invalid() -> crate::Error {
    Code::Blocked.err("cannot isolate a unique managed JSON member; original file retained")
}

fn skip_space(bytes: &[u8], mut pos: usize) -> usize {
    while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
        pos += 1;
    }
    pos
}

fn token<T: DeserializeOwned>(bytes: &[u8], start: usize) -> Result<(T, usize)> {
    let mut stream = serde_json::Deserializer::from_slice(&bytes[start..]).into_iter::<T>();
    let value = stream.next().ok_or_else(invalid)?.map_err(|_| invalid())?;
    Ok((value, start + stream.byte_offset()))
}

pub(super) fn preserve(old: &[u8], rendered: &[u8], pointer: &str) -> Result<Vec<u8>> {
    if old.iter().all(u8::is_ascii_whitespace) {
        return Ok(rendered.to_vec());
    }
    let expected: Value = serde_json::from_slice(rendered).map_err(|_| invalid())?;
    let segments = structured::parse_pointer(pointer)?;
    let mut desired = &expected;
    let mut start = skip_space(old, 0);
    let mut out = old.to_vec();
    for (depth, segment) in segments.iter().enumerate() {
        if old.get(start) != Some(&b'{') {
            return Err(invalid());
        }
        let mut pos = skip_space(old, start + 1);
        let mut comma = None;
        let mut found = None;
        while old.get(pos) != Some(&b'}') {
            let (key, end) = token::<String>(old, pos)?;
            let value = skip_space(old, skip_space(old, end) + 1);
            let (_, end) = token::<IgnoredAny>(old, value)?;
            let next = skip_space(old, end);
            if key == *segment {
                if found.is_some() {
                    return Err(invalid());
                }
                // Remove one adjacent comma along with a deleted member.
                let removal = match comma {
                    Some(prev) => prev..end,
                    None if old.get(next) == Some(&b',') => pos..next + 1,
                    None => pos..end,
                };
                found = Some((value..end, removal));
            }
            pos = next;
            if old.get(pos) == Some(&b',') {
                comma = Some(pos);
                pos = skip_space(old, pos + 1);
            }
        }
        let next = desired.get(segment);
        match (found, next) {
            (Some((range, _)), Some(child)) if depth + 1 < segments.len() => {
                start = range.start;
                desired = child;
                continue;
            }
            (Some((range, _)), Some(child)) => {
                let current: Value =
                    serde_json::from_slice(&old[range.clone()]).map_err(|_| invalid())?;
                if current != *child {
                    out.splice(range, serde_json::to_vec(child)?);
                }
            }
            (Some((_, removal)), None) => {
                out.drain(removal);
            }
            (None, Some(child)) => {
                let mut insert = serde_json::to_vec(segment)?;
                insert.push(b':');
                insert.extend(serde_json::to_vec(child)?);
                if skip_space(old, start + 1) != pos {
                    insert.push(b',');
                }
                out.splice(start + 1..start + 1, insert);
            }
            (None, None) => {}
        }
        break;
    }
    if serde_json::from_slice::<Value>(&out).map_err(|_| invalid())? != expected {
        return Err(invalid());
    }
    Ok(out)
}
