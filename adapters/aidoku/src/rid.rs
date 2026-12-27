//! Aidoku Resource Identifier (`Rid`) table mapping integer handles to typed host resources.

use std::collections::{BTreeMap, HashMap};

/// Integer handle used by Aidoku WASM guests to reference host-owned resources.
pub type Rid = i32;

/// HTTP method codes used by Aidoku's `net::init(method)` host import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AidokuHttpMethod {
    Get,
    Post,
    Head,
    Put,
    Delete,
}

impl AidokuHttpMethod {
    /// Converts Aidoku's integer method code (`0..=4`) into [`AidokuHttpMethod`].
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Get,
            1 => Self::Post,
            2 => Self::Head,
            3 => Self::Put,
            4 => Self::Delete,
            _ => Self::Get,
        }
    }

    /// Returns the uppercase HTTP method name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Head => "HEAD",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

/// Host-side HTTP request builder state referenced by a `Rid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AidokuHttpRequest {
    pub method: AidokuHttpMethod,
    pub url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
    pub timeout_secs: Option<u64>,
    pub response_rid: Option<Rid>,
}

impl AidokuHttpRequest {
    pub fn new(method: AidokuHttpMethod) -> Self {
        Self {
            method,
            url: None,
            headers: BTreeMap::new(),
            body: None,
            timeout_secs: None,
            response_rid: None,
        }
    }
}

/// Host-side HTTP response state referenced by a `Rid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AidokuHttpResponse {
    pub url: String,
    pub status_code: i32,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Typed host resource managed by [`RidTable`].
#[derive(Debug, Clone, PartialEq)]
pub enum AidokuResource {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<Rid>),
    Object(BTreeMap<String, Rid>),
    Html(String),
    Request(AidokuHttpRequest),
    Response(AidokuHttpResponse),
    Bytes(Vec<u8>),
}

impl AidokuResource {
    /// Returns raw byte slice representation for `std::buffer_len` / `std::read_buffer`.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::String(s) | Self::Html(s) => Some(s.as_bytes()),
            Self::Bytes(b) => Some(b.as_slice()),
            Self::Response(r) => Some(r.body.as_slice()),
            _ => None,
        }
    }
}

/// Per-instance resource descriptor table mapping `Rid` (`i32 >= 1`) to [`AidokuResource`].
#[derive(Debug, Default)]
pub struct RidTable {
    next_rid: Rid,
    entries: HashMap<Rid, AidokuResource>,
}

impl RidTable {
    /// Creates an empty [`RidTable`] starting handle allocation at `1`.
    pub fn new() -> Self {
        Self {
            next_rid: 1,
            entries: HashMap::new(),
        }
    }

    /// Inserts a resource and returns its newly allocated positive `Rid`.
    pub fn insert(&mut self, resource: AidokuResource) -> Rid {
        let mut rid = self.next_rid.max(1);
        while self.entries.contains_key(&rid) {
            rid = rid.checked_add(1).unwrap_or(1);
        }
        self.next_rid = rid.checked_add(1).unwrap_or(1);
        self.entries.insert(rid, resource);
        rid
    }

    /// Looks up a resource by `Rid`.
    pub fn get(&self, rid: Rid) -> Option<&AidokuResource> {
        if rid <= 0 {
            return None;
        }
        self.entries.get(&rid)
    }

    /// Looks up a mutable resource by `Rid`.
    pub fn get_mut(&mut self, rid: Rid) -> Option<&mut AidokuResource> {
        if rid <= 0 {
            return None;
        }
        self.entries.get_mut(&rid)
    }

    /// Removes and returns a resource by `Rid` (`std::destroy`).
    pub fn destroy(&mut self, rid: Rid) -> Option<AidokuResource> {
        if rid <= 0 {
            return None;
        }
        self.entries.remove(&rid)
    }

    /// Returns the byte slice backing `rid` if the resource is buffer-readable.
    pub fn buffer_bytes(&self, rid: Rid) -> Option<&[u8]> {
        self.get(rid).and_then(AidokuResource::as_bytes)
    }

    /// Returns the number of live resources in the table.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no resources are currently allocated.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Destroys all resources in the table.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rid_table_lifecycle_allocates_reads_mutates_and_destroys() {
        let mut table = RidTable::new();
        assert!(table.is_empty());

        let str_rid = table.insert(AidokuResource::String("hello".into()));
        assert_eq!(str_rid, 1);
        assert_eq!(table.buffer_bytes(str_rid), Some(b"hello".as_slice()));

        let req_rid = table.insert(AidokuResource::Request(AidokuHttpRequest::new(
            AidokuHttpMethod::Get,
        )));
        assert_eq!(req_rid, 2);
        if let Some(AidokuResource::Request(req)) = table.get_mut(req_rid) {
            req.url = Some("https://example.com".into());
        }
        assert!(matches!(
            table.get(req_rid),
            Some(AidokuResource::Request(r)) if r.url.as_deref() == Some("https://example.com")
        ));

        let html_rid = table.insert(AidokuResource::Html("<p>hi</p>".into()));
        let arr_rid = table.insert(AidokuResource::Array(vec![str_rid, html_rid]));
        let mut obj = BTreeMap::new();
        obj.insert("items".into(), arr_rid);
        let obj_rid = table.insert(AidokuResource::Object(obj));
        assert_eq!(table.len(), 5);

        assert!(table.destroy(str_rid).is_some());
        assert!(table.get(str_rid).is_none());
        assert!(table.destroy(str_rid).is_none());
        assert!(table.destroy(0).is_none());
        assert!(table.destroy(-1).is_none());
        assert_eq!(table.len(), 4);

        table.clear();
        assert!(table.is_empty());
        assert!(table.get(obj_rid).is_none());
    }
}
