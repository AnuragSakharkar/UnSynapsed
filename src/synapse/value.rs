//! A small non-executing reader for Chromium's structured-clone macro objects.
use super::store::{byte, field, int, take};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};

pub(super) fn decode(mut s: &[u8]) -> Result<Value> {
    int(&mut s)?; // object store version
    ensure!(byte(&mut s)? == 255, "Missing Chromium value header");
    let version = int(&mut s)?;
    if version >= 21 {
        ensure!(
            byte(&mut s)? == 254,
            "Unsupported wrapped or external record"
        );
        take(&mut s, 12)?;
    }
    ensure!(byte(&mut s)? == 255, "Missing V8 header");
    int(&mut s)?;
    let mut count = 0;
    let result = parse(&mut s, 0, &mut count)?;
    ensure!(s.iter().all(|b| *b == 0), "Unexpected trailing data");
    Ok(result)
}
fn tag(s: &mut &[u8]) -> Result<u8> {
    loop {
        let t = byte(s)?;
        if t != 0 {
            return Ok(t);
        }
    }
}
fn parse(s: &mut &[u8], depth: usize, count: &mut usize) -> Result<Value> {
    *count += 1;
    ensure!(depth < 64 && *count < 1_000_000, "Macro object too complex");
    Ok(match tag(s)? {
        b'0' | b'_' => Value::Null,
        b'T' => true.into(),
        b'F' => false.into(),
        b'I' => {
            let n = u32::try_from(int(s)?)?;
            (((n >> 1) as i32) ^ -((n & 1) as i32)).into()
        }
        b'U' => u32::try_from(int(s)?)?.into(),
        b'N' => {
            let n = f64::from_le_bytes(take(s, 8)?.try_into()?);
            if n.fract() == 0. && n.abs() < 9e15 {
                (n as i64).into()
            } else {
                n.into()
            }
        }
        b'"' => field(s)?
            .iter()
            .copied()
            .map(char::from)
            .collect::<String>()
            .into(),
        b'S' => std::str::from_utf8(field(s)?)?.into(),
        b'c' => {
            let b = field(s)?;
            ensure!(b.len() % 2 == 0, "Invalid Unicode");
            String::from_utf16(
                &b.chunks_exact(2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect::<Vec<_>>(),
            )?
            .into()
        }
        b'o' => {
            let mut m = Map::new();
            loop {
                let mut look = *s;
                if tag(&mut look)? == b'{' {
                    *s = look;
                    break;
                }
                let name = parse(s, depth + 1, count)?;
                let k = name.as_str().context("Non-string macro property")?;
                let v = parse(s, depth + 1, count)?;
                m.insert(k.to_owned(), v);
            }
            ensure!(int(s)? == m.len(), "Invalid property count");
            Value::Object(m)
        }
        b'A' => {
            let len = int(s)?;
            ensure!(len <= 100_000, "Macro array too large");
            let mut a = Vec::new();
            for _ in 0..len {
                a.push(parse(s, depth + 1, count)?)
            }
            ensure!(
                tag(s)? == b'$' && int(s)? == 0 && int(s)? == len,
                "Unexpected array properties"
            );
            Value::Array(a)
        }
        other => bail!("Unsupported structured value 0x{other:02x}"),
    })
}
#[test]
fn unicode_and_truncation() {
    let bytes = b"\x01\xff\x14\xff\x0fo\x22\x01nc\x02\x22\x6f{\x01";
    assert_eq!(decode(bytes).unwrap()["n"], "漢");
    for i in 0..bytes.len() {
        assert!(decode(&bytes[..i]).is_err());
    }
}
