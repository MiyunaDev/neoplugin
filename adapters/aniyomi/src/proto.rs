//! Clean-room protobuf wire reader for Tachiyomi / Aniyomi `index.pb` (gzipped protobuf).

use flate2::read::GzDecoder;
use std::io::Read;
use uee_adapter_api::AdapterError;
use uee_core::UeeError;

const MAX_UNCOMPRESSED_INDEX_BYTES: usize = 64 * 1024 * 1024;

/// Decoded source entry nested inside an Aniyomi/Tachiyomi protobuf `Extension`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoSourceRecord {
    pub id: i64,
    pub name: String,
    pub lang: String,
    pub base_url: String,
}

/// Decoded `Extension` record from `index.pb`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtoExtensionRecord {
    pub name: String,
    pub pkg: String,
    pub apk: String,
    pub icon_url: Option<String>,
    pub jar_url: Option<String>,
    pub code: u64,
    pub version: String,
    pub nsfw: bool,
    pub lang: Option<String>,
    pub sources: Vec<ProtoSourceRecord>,
}

/// Result of decoding an `index.pb` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPbIndex {
    pub extensions: Vec<ProtoExtensionRecord>,
    pub external_list_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireType {
    Varint,
    Fixed64,
    LengthDelimited,
    StartGroup,
    EndGroup,
    Fixed32,
}

impl WireType {
    fn from_u64(v: u64) -> Result<Self, UeeError> {
        match v & 0x07 {
            0 => Ok(Self::Varint),
            1 => Ok(Self::Fixed64),
            2 => Ok(Self::LengthDelimited),
            3 => Ok(Self::StartGroup),
            4 => Ok(Self::EndGroup),
            5 => Ok(Self::Fixed32),
            other => Err(AdapterError::InvalidPayload(format!(
                "Unsupported protobuf wire type {other}"
            ))
            .into()),
        }
    }
}

struct WireReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> WireReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn read_varint(&mut self) -> Result<u64, UeeError> {
        let mut result: u64 = 0;
        let mut shift = 0u32;
        while self.pos < self.buf.len() {
            let byte = self.buf[self.pos];
            self.pos += 1;
            if shift >= 64 {
                return Err(AdapterError::InvalidPayload(
                    "Protobuf varint overflow".into(),
                )
                .into());
            }
            result |= ((byte & 0x7F) as u64) << shift;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(AdapterError::InvalidPayload("Truncated protobuf varint".into()).into())
    }

    fn read_tag(&mut self) -> Result<(u32, WireType), UeeError> {
        let tag = self.read_varint()?;
        let field_number = u32::try_from(tag >> 3)
            .map_err(|_| AdapterError::InvalidPayload("Protobuf field number overflow".into()))?;
        if field_number == 0 {
            return Err(AdapterError::InvalidPayload(
                "Protobuf field number 0 is invalid".into(),
            )
            .into());
        }
        let wire_type = WireType::from_u64(tag)?;
        Ok((field_number, wire_type))
    }

    fn read_bytes(&mut self) -> Result<&'a [u8], UeeError> {
        let len_u64 = self.read_varint()?;
        let len = usize::try_from(len_u64)
            .map_err(|_| AdapterError::InvalidPayload("Protobuf length overflow".into()))?;
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| AdapterError::InvalidPayload("Protobuf length overflow".into()))?;
        if end > self.buf.len() {
            return Err(AdapterError::InvalidPayload(
                "Truncated protobuf length-delimited field".into(),
            )
            .into());
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_string(&mut self) -> Result<String, UeeError> {
        let bytes = self.read_bytes()?;
        String::from_utf8(bytes.to_vec())
            .map_err(|e| AdapterError::InvalidPayload(format!("Invalid UTF-8 in protobuf: {e}")).into())
    }

    fn skip_field(&mut self, wire_type: WireType) -> Result<(), UeeError> {
        match wire_type {
            WireType::Varint => {
                self.read_varint()?;
            }
            WireType::Fixed64 => {
                let end = self
                    .pos
                    .checked_add(8)
                    .ok_or_else(|| AdapterError::InvalidPayload("Protobuf offset overflow".into()))?;
                if end > self.buf.len() {
                    return Err(AdapterError::InvalidPayload(
                        "Truncated protobuf 64-bit field".into(),
                    )
                    .into());
                }
                self.pos = end;
            }
            WireType::LengthDelimited => {
                self.read_bytes()?;
            }
            WireType::Fixed32 => {
                let end = self
                    .pos
                    .checked_add(4)
                    .ok_or_else(|| AdapterError::InvalidPayload("Protobuf offset overflow".into()))?;
                if end > self.buf.len() {
                    return Err(AdapterError::InvalidPayload(
                        "Truncated protobuf 32-bit field".into(),
                    )
                    .into());
                }
                self.pos = end;
            }
            WireType::StartGroup | WireType::EndGroup => {
                return Err(AdapterError::InvalidPayload(
                    "Legacy protobuf groups are not supported".into(),
                )
                .into());
            }
        }
        Ok(())
    }
}

/// Returns `true` if `bytes` begins with the GZIP magic header (`0x1f 0x8b`).
pub fn is_gzip(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b
}

/// Decompresses gzipped `index.pb` bytes or returns `bytes` as-is if uncompressed.
pub fn maybe_gunzip(bytes: &[u8]) -> Result<Vec<u8>, UeeError> {
    if !is_gzip(bytes) {
        return Ok(bytes.to_vec());
    }
    let decoder = GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder
        .take((MAX_UNCOMPRESSED_INDEX_BYTES + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|e| AdapterError::InvalidPayload(format!("Failed gunzipping index.pb: {e}")))?;
    if out.len() > MAX_UNCOMPRESSED_INDEX_BYTES {
        return Err(AdapterError::InvalidPayload(format!(
            "Decompressed index.pb exceeds maximum size of {MAX_UNCOMPRESSED_INDEX_BYTES} bytes"
        ))
        .into());
    }
    Ok(out)
}

/// Decodes a Tachiyomi/Aniyomi `index.pb` payload (gzipped or raw protobuf wire bytes).
pub fn decode_index_pb(payload: &[u8]) -> Result<DecodedPbIndex, UeeError> {
    if payload.is_empty() {
        return Err(AdapterError::InvalidPayload("Empty index.pb payload".into()).into());
    }
    let raw = maybe_gunzip(payload)?;
    let mut reader = WireReader::new(&raw);
    let mut extensions = Vec::new();
    let mut field1_extensions = Vec::new();
    let mut has_store_extension_list = false;
    let mut external_list_url = None;

    while !reader.is_eof() {
        let (field, wire) = reader.read_tag()?;
        match (field, wire) {
            // Root store field 101: nested ExtensionList message
            (101, WireType::LengthDelimited) => {
                has_store_extension_list = true;
                let list_bytes = reader.read_bytes()?;
                decode_extension_list(list_bytes, &mut extensions)?;
            }
            // Root store field 102: external extensionListUrl string
            (102, WireType::LengthDelimited) => {
                external_list_url = Some(reader.read_string()?);
            }
            // Direct ExtensionList message uses repeated field 1, whereas Store uses field 1 for name
            (1, WireType::LengthDelimited) => {
                let ext_bytes = reader.read_bytes()?;
                if !has_store_extension_list {
                    if let Ok(rec) = decode_extension(ext_bytes) {
                        if !rec.pkg.is_empty() {
                            field1_extensions.push(rec);
                        }
                    }
                }
            }
            _ => reader.skip_field(wire)?,
        }
    }

    if extensions.is_empty() && !field1_extensions.is_empty() {
        extensions = field1_extensions;
    }

    Ok(DecodedPbIndex {
        extensions,
        external_list_url,
    })
}

fn decode_extension_list(
    bytes: &[u8],
    out: &mut Vec<ProtoExtensionRecord>,
) -> Result<(), UeeError> {
    let mut reader = WireReader::new(bytes);
    while !reader.is_eof() {
        let (field, wire) = reader.read_tag()?;
        match (field, wire) {
            (1, WireType::LengthDelimited) => {
                let ext_bytes = reader.read_bytes()?;
                out.push(decode_extension(ext_bytes)?);
            }
            _ => reader.skip_field(wire)?,
        }
    }
    Ok(())
}

fn decode_extension(bytes: &[u8]) -> Result<ProtoExtensionRecord, UeeError> {
    let mut reader = WireReader::new(bytes);
    let mut rec = ProtoExtensionRecord::default();

    while !reader.is_eof() {
        let (field, wire) = reader.read_tag()?;
        match (field, wire) {
            (1, WireType::LengthDelimited) => rec.name = reader.read_string()?,
            (2, WireType::LengthDelimited) => rec.pkg = reader.read_string()?,
            (3, WireType::LengthDelimited) => {
                let res_bytes = reader.read_bytes()?;
                decode_resources(res_bytes, &mut rec)?;
            }
            (5, WireType::Varint) => rec.code = reader.read_varint()?,
            (6, WireType::LengthDelimited) => rec.version = reader.read_string()?,
            (7, WireType::Varint) => {
                let content_warning = reader.read_varint()?;
                rec.nsfw = content_warning >= 2;
            }
            (8, WireType::LengthDelimited) => {
                let src_bytes = reader.read_bytes()?;
                rec.sources.push(decode_source(src_bytes)?);
            }
            _ => reader.skip_field(wire)?,
        }
    }

    // Collapse distinct source languages: single lang -> Some(lang), multiple -> Some("all")
    let mut distinct_langs: Vec<String> = Vec::new();
    for src in &rec.sources {
        let l = src.lang.trim();
        if !l.is_empty() && !distinct_langs.iter().any(|existing| existing == l) {
            distinct_langs.push(l.to_string());
        }
    }
    rec.lang = match distinct_langs.len() {
        0 => None,
        1 => Some(distinct_langs.remove(0)),
        _ => Some("all".to_string()),
    };

    Ok(rec)
}

fn decode_resources(bytes: &[u8], rec: &mut ProtoExtensionRecord) -> Result<(), UeeError> {
    let mut reader = WireReader::new(bytes);
    while !reader.is_eof() {
        let (field, wire) = reader.read_tag()?;
        match (field, wire) {
            (1, WireType::LengthDelimited) => rec.apk = reader.read_string()?,
            (2, WireType::LengthDelimited) => rec.icon_url = Some(reader.read_string()?),
            (501, WireType::LengthDelimited) => rec.jar_url = Some(reader.read_string()?),
            _ => reader.skip_field(wire)?,
        }
    }
    Ok(())
}

fn decode_source(bytes: &[u8]) -> Result<ProtoSourceRecord, UeeError> {
    let mut reader = WireReader::new(bytes);
    let mut id: i64 = 0;
    let mut name = String::new();
    let mut lang = String::new();
    let mut base_url = String::new();

    while !reader.is_eof() {
        let (field, wire) = reader.read_tag()?;
        match (field, wire) {
            (1, WireType::Varint) => id = reader.read_varint()? as i64,
            (2, WireType::LengthDelimited) => name = reader.read_string()?,
            (3, WireType::LengthDelimited) => lang = reader.read_string()?,
            (4, WireType::LengthDelimited) => base_url = reader.read_string()?,
            _ => reader.skip_field(wire)?,
        }
    }

    Ok(ProtoSourceRecord {
        id,
        name,
        lang,
        base_url,
    })
}

/// Minimal protobuf wire encoder used by tests to construct `index.pb` fixtures.
#[doc(hidden)]
pub mod test_wire {
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    pub fn push_varint(out: &mut Vec<u8>, mut val: u64) {
        loop {
            let byte = (val & 0x7F) as u8;
            val >>= 7;
            if val == 0 {
                out.push(byte);
                break;
            } else {
                out.push(byte | 0x80);
            }
        }
    }

    pub fn push_tag(out: &mut Vec<u8>, field: u32, wire_type: u8) {
        push_varint(out, ((field as u64) << 3) | (wire_type as u64));
    }

    pub fn push_bytes_field(out: &mut Vec<u8>, field: u32, data: &[u8]) {
        push_tag(out, field, 2);
        push_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    pub fn push_string_field(out: &mut Vec<u8>, field: u32, s: &str) {
        push_bytes_field(out, field, s.as_bytes());
    }

    pub fn push_varint_field(out: &mut Vec<u8>, field: u32, val: u64) {
        push_tag(out, field, 0);
        push_varint(out, val);
    }

    pub fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw).unwrap();
        enc.finish().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::test_wire::*;
    use super::*;

    fn encode_extension_fixture(
        name: &str,
        pkg: &str,
        apk: &str,
        icon: &str,
        jar: Option<&str>,
        code: u64,
        version: &str,
        content_warning: u64,
        sources: &[(i64, &str, &str)],
    ) -> Vec<u8> {
        let mut ext = Vec::new();
        push_string_field(&mut ext, 1, name);
        push_string_field(&mut ext, 2, pkg);

        let mut res = Vec::new();
        push_string_field(&mut res, 1, apk);
        push_string_field(&mut res, 2, icon);
        if let Some(j) = jar {
            push_string_field(&mut res, 501, j);
        }
        push_bytes_field(&mut ext, 3, &res);

        push_varint_field(&mut ext, 5, code);
        push_string_field(&mut ext, 6, version);
        push_varint_field(&mut ext, 7, content_warning);

        for &(id, sname, lang) in sources {
            let mut src = Vec::new();
            push_varint_field(&mut src, 1, id as u64);
            push_string_field(&mut src, 2, sname);
            push_string_field(&mut src, 3, lang);
            push_bytes_field(&mut ext, 8, &src);
        }
        ext
    }

    #[test]
    fn decodes_gzipped_index_pb_with_sources_and_jar() {
        let ext1 = encode_extension_fixture(
            "Aniyomi: SampleAnime",
            "eu.kanade.tachiyomi.animeextension.en.sample",
            "aniyomi-en.sample-v1.4.2.apk",
            "https://repo.example/icon/sample.png",
            Some("https://repo.example/jar/sample.jar"),
            42,
            "1.4.2",
            0,
            &[(9001, "SampleAnime", "en")],
        );
        let ext2 = encode_extension_fixture(
            "Tachiyomi: MultiLangManga",
            "eu.kanade.tachiyomi.extension.all.multi",
            "tachiyomi-all.multi-v1.4.9.apk",
            "https://repo.example/icon/multi.png",
            None,
            9,
            "1.4.9",
            2,
            &[(100, "Multi EN", "en"), (101, "Multi JA", "ja")],
        );

        let mut list = Vec::new();
        push_bytes_field(&mut list, 1, &ext1);
        push_bytes_field(&mut list, 1, &ext2);

        let mut root = Vec::new();
        push_bytes_field(&mut root, 101, &list);

        let gz = gzip_bytes(&root);
        assert!(is_gzip(&gz));

        let decoded = decode_index_pb(&gz).unwrap();
        assert_eq!(decoded.extensions.len(), 2);

        let first = &decoded.extensions[0];
        assert_eq!(first.name, "Aniyomi: SampleAnime");
        assert_eq!(first.pkg, "eu.kanade.tachiyomi.animeextension.en.sample");
        assert_eq!(first.apk, "aniyomi-en.sample-v1.4.2.apk");
        assert_eq!(
            first.jar_url.as_deref(),
            Some("https://repo.example/jar/sample.jar")
        );
        assert_eq!(first.code, 42);
        assert_eq!(first.version, "1.4.2");
        assert!(!first.nsfw);
        assert_eq!(first.lang.as_deref(), Some("en"));
        assert_eq!(first.sources[0].id, 9001);

        let second = &decoded.extensions[1];
        assert!(second.nsfw);
        assert_eq!(second.lang.as_deref(), Some("all"));
        assert_eq!(second.sources.len(), 2);
    }

    #[test]
    fn decodes_store_pb_with_metadata_fields_and_field_101() {
        let ext = encode_extension_fixture(
            "Keiyoushi: SampleManga",
            "eu.kanade.tachiyomi.extension.en.sample",
            "tachiyomi-en.sample-v1.4.10.apk",
            "https://repo.example/icon/sample.png",
            None,
            10,
            "1.4.10",
            0,
            &[(4242, "SampleManga", "en")],
        );

        let mut list = Vec::new();
        push_bytes_field(&mut list, 1, &ext);

        let mut root = Vec::new();
        push_string_field(&mut root, 1, "Keiyoushi");
        push_string_field(&mut root, 2, "KEI");
        push_bytes_field(&mut root, 3, &[0u8; 64]);
        push_string_field(&mut root, 4, "https://example.com");
        push_bytes_field(&mut root, 101, &list);

        let gz = gzip_bytes(&root);
        let decoded = decode_index_pb(&gz).unwrap();
        assert_eq!(decoded.extensions.len(), 1);
        assert_eq!(decoded.extensions[0].name, "Keiyoushi: SampleManga");
        assert_eq!(
            decoded.extensions[0].pkg,
            "eu.kanade.tachiyomi.extension.en.sample"
        );
    }

    #[test]
    fn rejects_truncated_protobuf_payload() {
        // Field 1, wire type 2, length 10, but only 2 bytes follow
        let bad = vec![0x0A, 0x0A, 0x61, 0x62];
        assert!(decode_index_pb(&bad).is_err());
    }
}
