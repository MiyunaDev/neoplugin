use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// Legado JSON book-source definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegadoBookSource {
    #[serde(default)]
    pub id: Option<String>,
    pub book_source_name: String,
    pub book_source_url: String,
    #[serde(default)]
    pub book_source_group: Option<String>,
    #[serde(default)]
    pub book_source_type: Option<i64>,
    #[serde(default)]
    pub search_url: Option<String>,
    #[serde(default)]
    pub explore_url: Option<String>,
    #[serde(default)]
    pub header: Option<Value>,
    #[serde(default)]
    pub rule_search: Option<LegadoRuleSearch>,
    #[serde(default)]
    pub rule_explore: Option<LegadoRuleSearch>,
    #[serde(default)]
    pub rule_book_info: Option<LegadoRuleBookInfo>,
    #[serde(default)]
    pub rule_toc: Option<LegadoRuleToc>,
    #[serde(default)]
    pub rule_content: Option<LegadoRuleContent>,
    #[serde(default)]
    pub weight: Option<i64>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub last_update_time: Option<i64>,
    #[serde(default)]
    pub version: Option<String>,
}

impl LegadoBookSource {
    /// Parses `header` (either a JSON object or a JSON-encoded string) into a header map.
    pub fn parsed_headers(&self) -> HashMap<String, String> {
        let Some(val) = &self.header else {
            return HashMap::new();
        };
        match val {
            Value::Object(map) => map
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect(),
            Value::String(s) if !s.trim().is_empty() => {
                serde_json::from_str::<HashMap<String, String>>(s).unwrap_or_default()
            }
            _ => HashMap::new(),
        }
    }
}

/// Legado `ruleSearch` / `ruleExplore` rule set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegadoRuleSearch {
    #[serde(default)]
    pub book_list: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub book_url: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub intro: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub last_chapter: Option<String>,
}

/// Legado `ruleBookInfo` rule set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegadoRuleBookInfo {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub intro: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub last_chapter: Option<String>,
    #[serde(default)]
    pub toc_url: Option<String>,
}

/// Legado `ruleToc` rule set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegadoRuleToc {
    #[serde(default)]
    pub chapter_list: Option<String>,
    #[serde(default)]
    pub chapter_name: Option<String>,
    #[serde(default)]
    pub chapter_url: Option<String>,
    #[serde(default)]
    pub update_time: Option<String>,
}

/// Legado `ruleContent` rule set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegadoRuleContent {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub next_content_url: Option<String>,
    #[serde(default)]
    pub replace_regex: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}
