//! Pure-Rust CSS/JSOUP-style rule engine for Legado book sources.

pub mod error;
pub mod selector;
pub mod url_template;

pub use error::RuleEngineError;
pub use selector::ReplacementRule;
pub use url_template::LegadoUrlSpec;

/// Pure-Rust evaluator for Legado CSS/JSOUP-style rules, regex replacements, and URL templates.
#[derive(Debug, Default, Clone, Copy)]
pub struct LegadoRuleEngine;

impl LegadoRuleEngine {
    /// Creates a new [`LegadoRuleEngine`].
    pub fn new() -> Self {
        Self
    }

    /// Selects matching elements' outer HTML strings for list iteration.
    pub fn select_elements(&self, html: &str, rule: &str) -> Result<Vec<String>, RuleEngineError> {
        selector::select_elements(html, rule)
    }

    /// Extracts a list of strings from `html` using `rule`.
    pub fn select_list(&self, html: &str, rule: &str) -> Result<Vec<String>, RuleEngineError> {
        selector::select_list(html, rule)
    }

    /// Extracts a single string from `html` using `rule`, returning `None` if empty or unmatched.
    pub fn select_string(
        &self,
        html: &str,
        rule: &str,
    ) -> Result<Option<String>, RuleEngineError> {
        selector::select_string(html, rule)
    }

    /// Interpolates `{{@@selector}}` placeholders inside a rule or URL template.
    pub fn interpolate_rule(&self, html: &str, template: &str) -> Result<String, RuleEngineError> {
        selector::interpolate_rule(html, template)
    }

    /// Parses `##pattern##replacement` (and `###`) replacement specifications.
    pub fn parse_replacements(&self, spec: &str) -> Vec<ReplacementRule> {
        selector::parse_replacement_rules(spec)
    }

    /// Applies `##pattern##replacement` rules to `input`.
    pub fn apply_replacements(&self, input: &str, spec: &str) -> Result<String, RuleEngineError> {
        let rules = selector::parse_replacement_rules(spec);
        selector::apply_replacements(input, &rules)
    }

    /// Expands a URL template (`{{key}}`, `{{searchKey}}`, `{{page}}`, `{{baseUrl}}`, `<...{{page}}...>`).
    pub fn expand_url(
        &self,
        template: &str,
        key: Option<&str>,
        page: u32,
        base_url: Option<&str>,
    ) -> String {
        url_template::expand_url_template(template, key, page, base_url)
    }

    /// Parses and expands a Legado URL or `url,{"method":...,"body":...,"headers":...}` spec.
    pub fn build_url(
        &self,
        template: &str,
        key: Option<&str>,
        page: u32,
        base_url: Option<&str>,
    ) -> Result<LegadoUrlSpec, RuleEngineError> {
        url_template::build_url_spec(template, key, page, base_url)
    }

    /// Resolves a potentially relative URL against `base_url`.
    pub fn resolve_url(&self, base_url: Option<&str>, target: &str) -> Option<String> {
        url_template::resolve_url(base_url, target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_HTML: &str = r#"
    <!DOCTYPE html>
    <html>
      <body>
        <div class="header">
          <h1>Library <span>Catalog</span></h1>
        </div>
        <div class="meta">
          <p>Author: <span>Jane Doe</span></p>
          <p class="summary">Line one<br/>Line two</p>
        </div>
        <ul class="books">
          <li class="book" data-id="101">
            <a href="/book/101" title="First Book">First Book 【New】</a>
            <img data-src="/covers/101.jpg" alt="cover"/>
            <span class="author">Jane Doe</span>
          </li>
          <li class="book" data-id="102">
            <a href="/book/102" title="Second Book">Second Book</a>
            <img src="/covers/102.jpg" alt="cover"/>
            <span class="author">John Smith</span>
          </li>
          <li class="book" data-id="103">
            <a href="/book/103" title="Third Book">Third Book</a>
            <img data-original="/covers/103.jpg" alt="cover"/>
            <span class="author">Alice</span>
          </li>
        </ul>
        <div class="info">
          <span class="label">Status:</span>
          <span class="value">Completed</span>
        </div>
      </body>
    </html>
    "#;

    #[test]
    fn css_selector_and_attr_variants() {
        let engine = LegadoRuleEngine::new();

        assert_eq!(
            engine.select_string(SAMPLE_HTML, "div.header h1@text").unwrap(),
            Some("Library Catalog".into())
        );
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "div.header h1@ownText").unwrap(),
            Some("Library".into())
        );
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "p.summary@textNodes").unwrap(),
            Some("Line one\nLine two".into())
        );
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "div.header h1@html").unwrap(),
            Some("Library <span>Catalog</span>".into())
        );
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "li.book a@href").unwrap(),
            Some("/book/101".into())
        );
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "li.book a@title").unwrap(),
            Some("First Book".into())
        );
        // @src falls back to data-src and data-original
        assert_eq!(
            engine.select_list(SAMPLE_HTML, "li.book img@src").unwrap(),
            vec![
                "/covers/101.jpg".to_string(),
                "/covers/102.jpg".to_string(),
                "/covers/103.jpg".to_string(),
            ]
        );
    }

    #[test]
    fn fallback_operator_selects_first_non_empty() {
        let engine = LegadoRuleEngine::new();
        let res = engine
            .select_string(SAMPLE_HTML, "div.missing@text || div.header h1@ownText")
            .unwrap();
        assert_eq!(res, Some("Library".into()));

        let list = engine
            .select_list(SAMPLE_HTML, "ul.none li@text || ul.books span.author@text")
            .unwrap();
        assert_eq!(list, vec!["Jane Doe", "John Smith", "Alice"]);
    }

    #[test]
    fn regex_replacements_all_and_first_match() {
        let engine = LegadoRuleEngine::new();

        // Replace all
        let all = engine
            .select_string(SAMPLE_HTML, r#"li.book.0 a@text##\s*【.*?】##"#)
            .unwrap();
        assert_eq!(all, Some("First Book".into()));

        // Replace first match only (###)
        let html = "<p>foo bar foo baz</p>";
        let first_only = engine
            .select_string(html, "p@text##foo##qux###")
            .unwrap();
        assert_eq!(first_only, Some("qux bar foo baz".into()));

        let replace_all = engine
            .select_string(html, "p@text##foo##qux")
            .unwrap();
        assert_eq!(replace_all, Some("qux bar qux baz".into()));
    }

    #[test]
    fn index_selection_and_exclusion() {
        let engine = LegadoRuleEngine::new();

        // Positive & negative single index
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "ul.books li.1 span.author@text").unwrap(),
            Some("John Smith".into())
        );
        assert_eq!(
            engine.select_string(SAMPLE_HTML, "ul.books li.-1 span.author@text").unwrap(),
            Some("Alice".into())
        );

        // Exclusion !0 and !-1
        assert_eq!(
            engine.select_list(SAMPLE_HTML, "ul.books li!0 span.author@text").unwrap(),
            vec!["John Smith", "Alice"]
        );
        assert_eq!(
            engine.select_list(SAMPLE_HTML, "ul.books li!-1 span.author@text").unwrap(),
            vec!["Jane Doe", "John Smith"]
        );
    }

    #[test]
    fn contains_and_contains_own_pseudo_selectors() {
        let engine = LegadoRuleEngine::new();

        assert_eq!(
            engine
                .select_string(SAMPLE_HTML, "div.meta p:contains(Jane) span@text")
                .unwrap(),
            Some("Jane Doe".into())
        );
        assert_eq!(
            engine
                .select_string(SAMPLE_HTML, "div.info span:containsOwn(Status:) + span@text")
                .unwrap(),
            Some("Completed".into())
        );
        assert_eq!(
            engine
                .select_string(SAMPLE_HTML, "li.book:contains(John) a@href")
                .unwrap(),
            Some("/book/102".into())
        );
    }

    #[test]
    fn url_template_expansion_and_post_spec() {
        let engine = LegadoRuleEngine::new();

        let p1 = engine
            .build_url(
                "{{baseUrl}}/search?q={{key}}<&page={{page}}>",
                Some("dark fantasy"),
                1,
                Some("https://novel.example"),
            )
            .unwrap();
        assert_eq!(p1.url, "https://novel.example/search?q=dark%20fantasy");
        assert_eq!(p1.method, "GET");

        let p2 = engine
            .build_url(
                "{{baseUrl}}/search?q={{key}}<&page={{page}}>",
                Some("dark fantasy"),
                2,
                Some("https://novel.example"),
            )
            .unwrap();
        assert_eq!(p2.url, "https://novel.example/search?q=dark%20fantasy&page=2");

        let post = engine
            .build_url(
                r#"/api/search,{"method":"POST","body":"kw={{key}}&p={{page}}","headers":{"X-Test":"1"}}"#,
                Some("hero"),
                3,
                Some("https://novel.example"),
            )
            .unwrap();
        assert_eq!(post.url, "https://novel.example/api/search");
        assert_eq!(post.method, "POST");
        assert_eq!(post.body.as_deref(), Some("kw=hero&p=3"));
        assert_eq!(post.headers.get("X-Test").map(String::as_str), Some("1"));
    }

    #[test]
    fn fragment_empty_selector_and_interpolation() {
        let engine = LegadoRuleEngine::new();
        let frag = r#"<a href="/ch/1" data-num="1">Chapter 1</a>"#;
        assert_eq!(engine.select_string(frag, "@href").unwrap(), Some("/ch/1".into()));
        assert_eq!(engine.select_string(frag, "@text").unwrap(), Some("Chapter 1".into()));
        assert_eq!(engine.select_string(frag, "@data-num").unwrap(), Some("1".into()));

        let detail = r#"<div class="toc"><a href="/book/1/toc">Chapters</a></div>"#;
        let toc_url = engine
            .interpolate_rule(detail, "https://novel.example{{@@div.toc a@href}}")
            .unwrap();
        assert_eq!(toc_url, "https://novel.example/book/1/toc");
    }
}
