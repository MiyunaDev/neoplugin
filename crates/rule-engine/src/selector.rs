use crate::error::RuleEngineError;
use regex::RegexBuilder;
use scraper::{ElementRef, Html, Node, Selector};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacementRule {
    pub pattern: String,
    pub replacement: String,
    pub first_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum IndexOp {
    Select(isize),
    Exclude(Vec<isize>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Debug, Clone)]
enum PseudoFilter {
    Contains(String),
    ContainsOwn(String),
}

#[derive(Debug, Clone)]
struct SelectorStep {
    combinator: Option<Combinator>,
    css: String,
    pseudos: Vec<PseudoFilter>,
    index_ops: Vec<IndexOp>,
}

/// Parses an HTML string into a `scraper::Html` tree, returning `(doc, is_full_document)`.
pub fn parse_html(html: &str) -> (Html, bool) {
    let prefix: String = html.chars().take(256).collect();
    let lower = prefix.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<html") {
        (Html::parse_document(html), true)
    } else {
        (Html::parse_fragment(html), false)
    }
}

/// Selects matching elements' outer HTML strings for list iteration (`ruleSearch.bookList`, `ruleToc.chapterList`, etc.).
pub fn select_elements(html: &str, rule: &str) -> Result<Vec<String>, RuleEngineError> {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let (doc, is_full) = parse_html(html);
    for branch in split_outside(trimmed, "||") {
        let branch = branch.trim();
        if branch.is_empty() {
            continue;
        }
        // Strip any trailing ##... or @attr if someone accidentally included them on a list rule.
        let (sel_expr, _) = split_replacements(branch);
        let (sel_part, _) = split_selector_and_attr(sel_expr);
        let elements = eval_selector(&doc, is_full, sel_part)?;
        if !elements.is_empty() {
            return Ok(elements.into_iter().map(|el| el.html()).collect());
        }
    }
    Ok(Vec::new())
}

/// Selects a list of extracted strings from `html` using `rule` (supporting `||`, `@attr`, `!N`/`.N`, `:contains`, `##`).
pub fn select_list(html: &str, rule: &str) -> Result<Vec<String>, RuleEngineError> {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let (doc, is_full) = parse_html(html);
    for branch in split_outside(trimmed, "||") {
        let branch = branch.trim();
        if branch.is_empty() {
            continue;
        }
        let (sel_expr, replacements) = split_replacements(branch);
        let (sel_part, attr_part) = split_selector_and_attr(sel_expr);
        let elements = eval_selector(&doc, is_full, sel_part)?;
        if elements.is_empty() {
            continue;
        }

        let mut results = Vec::with_capacity(elements.len());
        for el in elements {
            let raw = extract_attr(el, attr_part);
            let replaced = apply_replacements(&raw, &replacements)?;
            let val = replaced.trim().to_string();
            if !val.is_empty() {
                results.push(val);
            }
        }
        if !results.is_empty() {
            return Ok(results);
        }
    }
    Ok(Vec::new())
}

/// Selects a single string from `html` using `rule`.
///
/// For attribute extractions (`@href`, `@src`, `@<custom>`), returns the first non-empty match.
/// For text/html extractions (`@text`, `@textNodes`, `@ownText`, `@html`), joins multiple matched
/// elements with `"\n"` before applying `##` regex replacements.
pub fn select_string(html: &str, rule: &str) -> Result<Option<String>, RuleEngineError> {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let (doc, is_full) = parse_html(html);
    for branch in split_outside(trimmed, "||") {
        let branch = branch.trim();
        if branch.is_empty() {
            continue;
        }
        let (sel_expr, replacements) = split_replacements(branch);
        let (sel_part, attr_part) = split_selector_and_attr(sel_expr);
        let elements = eval_selector(&doc, is_full, sel_part)?;
        if elements.is_empty() {
            continue;
        }

        let is_single_attr = matches!(
            attr_part,
            Some(a) if !matches!(a, "text" | "textNodes" | "ownText" | "html" | "outerHtml")
        );

        let raw_joined = if is_single_attr {
            elements
                .into_iter()
                .map(|el| extract_attr(el, attr_part))
                .find(|s| !s.trim().is_empty())
                .unwrap_or_default()
        } else {
            let parts: Vec<String> = elements
                .into_iter()
                .map(|el| extract_attr(el, attr_part))
                .filter(|s| !s.trim().is_empty())
                .collect();
            parts.join("\n")
        };

        let replaced = apply_replacements(&raw_joined, &replacements)?;
        let final_str = replaced.trim().to_string();
        if !final_str.is_empty() {
            return Ok(Some(final_str));
        }
    }
    Ok(None)
}

/// Interpolates `{{@@selector}}` placeholders inside a template string (such as `ruleBookInfo.tocUrl`).
pub fn interpolate_rule(html: &str, template: &str) -> Result<String, RuleEngineError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{@@") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        if let Some(end) = after.find("}}") {
            let inner_rule = after[..end].trim();
            if let Some(val) = select_string(html, inner_rule)? {
                out.push_str(&val);
            }
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            return Ok(out);
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Parses a `##pattern##replacement` (or `###`) rule suffix into [`ReplacementRule`] items.
pub fn parse_replacement_rules(spec: &str) -> Vec<ReplacementRule> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let body = trimmed.strip_prefix("##").unwrap_or(trimmed);
    let ends_with_triple = body.ends_with("###");
    let segments: Vec<&str> = body.split("###").collect();

    let mut rules = Vec::new();
    let active_len = if ends_with_triple {
        segments.len().saturating_sub(1)
    } else {
        segments.len()
    };

    for (idx, seg) in segments.iter().take(active_len).enumerate() {
        if seg.is_empty() {
            continue;
        }
        let first_only = ends_with_triple && idx + 1 == active_len;
        if let Some((pat, rep)) = seg.split_once("##") {
            rules.push(ReplacementRule {
                pattern: pat.to_string(),
                replacement: rep.to_string(),
                first_only,
            });
        } else {
            rules.push(ReplacementRule {
                pattern: (*seg).to_string(),
                replacement: String::new(),
                first_only,
            });
        }
    }
    rules
}

/// Applies a sequence of [`ReplacementRule`]s to `input` using multi-line regexes.
pub fn apply_replacements(
    input: &str,
    rules: &[ReplacementRule],
) -> Result<String, RuleEngineError> {
    let mut current = input.to_string();
    for rule in rules {
        if rule.pattern.is_empty() {
            continue;
        }
        let re = RegexBuilder::new(&rule.pattern)
            .multi_line(true)
            .build()
            .map_err(|e| RuleEngineError::InvalidRegex {
                pattern: rule.pattern.clone(),
                reason: e.to_string(),
            })?;
        current = if rule.first_only {
            re.replace(&current, rule.replacement.as_str()).into_owned()
        } else {
            re.replace_all(&current, rule.replacement.as_str())
                .into_owned()
        };
    }
    Ok(current)
}

fn split_replacements(branch: &str) -> (&str, Vec<ReplacementRule>) {
    if let Some(idx) = find_outside(branch, "##") {
        let (left, right) = branch.split_at(idx);
        (left.trim(), parse_replacement_rules(right))
    } else {
        (branch.trim(), Vec::new())
    }
}

fn split_selector_and_attr(expr: &str) -> (&str, Option<&str>) {
    let bytes = expr.as_bytes();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;

    // Scan from right to left to find the last unescaped, top-level `@`.
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q && (i == 0 || bytes[i - 1] != b'\\') {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b')' => paren_depth += 1,
            b'(' => paren_depth = paren_depth.saturating_sub(1),
            b']' => bracket_depth += 1,
            b'[' => bracket_depth = bracket_depth.saturating_sub(1),
            b'@' if paren_depth == 0 && bracket_depth == 0 => {
                // Skip `@@` literal escape.
                if i > 0 && bytes[i - 1] == b'@' {
                    i -= 1;
                    continue;
                }
                let sel = expr[..i].trim();
                let attr = expr[i + 1..].trim();
                return (sel, if attr.is_empty() { None } else { Some(attr) });
            }
            _ => {}
        }
    }
    (expr.trim(), None)
}

fn eval_selector<'a>(
    doc: &'a Html,
    is_full_doc: bool,
    raw_selector: &str,
) -> Result<Vec<ElementRef<'a>>, RuleEngineError> {
    let trimmed = raw_selector.trim();
    if trimmed.is_empty() {
        return Ok(root_elements(doc, is_full_doc));
    }

    let needs_step_eval = trimmed.contains(":contains(")
        || trimmed.contains(":containsOwn(")
        || trimmed.contains('!')
        || has_numeric_dot_index(trimmed);

    if needs_step_eval {
        eval_step_selector(doc, trimmed)
    } else {
        let sel = Selector::parse(trimmed).map_err(|e| RuleEngineError::InvalidSelector {
            selector: trimmed.to_string(),
            reason: format!("{e:?}"),
        })?;
        Ok(doc.select(&sel).collect())
    }
}

fn has_numeric_dot_index(s: &str) -> bool {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'.' {
            if let Some(&next) = bytes.get(i + 1) {
                if next.is_ascii_digit()
                    || (next == b'-' && bytes.get(i + 2).is_some_and(|b| b.is_ascii_digit()))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn root_elements<'a>(doc: &'a Html, is_full_doc: bool) -> Vec<ElementRef<'a>> {
    let root = doc.root_element();
    if is_full_doc {
        vec![root]
    } else {
        let children: Vec<ElementRef<'a>> = root.children().filter_map(ElementRef::wrap).collect();
        if children.is_empty() {
            vec![root]
        } else {
            children
        }
    }
}

fn extract_index_ops(input: &str) -> (&str, Vec<IndexOp>) {
    let mut current = input.trim();
    let mut ops_rev = Vec::new();

    loop {
        if let Some((head, indices)) = try_strip_exclude_suffix(current) {
            ops_rev.push(IndexOp::Exclude(indices));
            current = head;
            continue;
        }
        if let Some((head, idx)) = try_strip_select_suffix(current) {
            ops_rev.push(IndexOp::Select(idx));
            current = head;
            continue;
        }
        break;
    }

    ops_rev.reverse();
    (current, ops_rev)
}

fn try_strip_exclude_suffix(s: &str) -> Option<(&str, Vec<isize>)> {
    let bang_pos = s.rfind('!')?;
    // Ensure `!` is not inside `[...]` or `(...)` (e.g. `[attr!=val]`).
    let after = &s[bang_pos + 1..];
    if after.is_empty() || after.contains([']', ')']) {
        return None;
    }
    let mut indices = Vec::new();
    for part in after.split(',') {
        let n = part.trim().parse::<isize>().ok()?;
        indices.push(n);
    }
    Some((s[..bang_pos].trim_end(), indices))
}

fn try_strip_select_suffix(s: &str) -> Option<(&str, isize)> {
    let dot_pos = s.rfind('.')?;
    let after = &s[dot_pos + 1..];
    if after.is_empty() || after.contains([']', ')']) {
        return None;
    }
    // Only treat `.N` or `.-N` as an index selector, never CSS class names.
    let first_ok = after.starts_with('-') || after.chars().next().is_some_and(|c| c.is_ascii_digit());
    if !first_ok {
        return None;
    }
    let n = after.parse::<isize>().ok()?;
    Some((s[..dot_pos].trim_end(), n))
}

fn apply_index_op<'a>(elements: Vec<ElementRef<'a>>, op: &IndexOp) -> Vec<ElementRef<'a>> {
    let len = elements.len() as isize;
    if len == 0 {
        return elements;
    }
    match op {
        IndexOp::Select(raw_idx) => {
            let resolved = if *raw_idx < 0 { len + raw_idx } else { *raw_idx };
            if resolved >= 0 && resolved < len {
                vec![elements[resolved as usize]]
            } else {
                Vec::new()
            }
        }
        IndexOp::Exclude(raw_indices) => {
            let excluded: HashSet<usize> = raw_indices
                .iter()
                .filter_map(|&raw| {
                    let resolved = if raw < 0 { len + raw } else { raw };
                    if resolved >= 0 && resolved < len {
                        Some(resolved as usize)
                    } else {
                        None
                    }
                })
                .collect();
            elements
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !excluded.contains(i))
                .map(|(_, el)| el)
                .collect()
        }
    }
}

fn eval_step_selector<'a>(
    doc: &'a Html,
    selector: &str,
) -> Result<Vec<ElementRef<'a>>, RuleEngineError> {
    let steps = parse_combinator_steps(selector)?;
    if steps.is_empty() {
        return Ok(Vec::new());
    }

    let first = &steps[0];
    let first_sel = parse_css_or_star(&first.css)?;
    let mut current: Vec<ElementRef<'a>> = doc
        .select(&first_sel)
        .filter(|el| matches_pseudos(*el, &first.pseudos))
        .collect();
    for op in &first.index_ops {
        current = apply_index_op(current, op);
    }

    for step in &steps[1..] {
        let step_sel = parse_css_or_star(&step.css)?;
        let mut next = Vec::new();
        let mut seen = HashSet::new();

        for el in &current {
            let candidates: Vec<ElementRef<'a>> = match step.combinator.unwrap_or(Combinator::Descendant) {
                Combinator::Descendant => el.select(&step_sel).filter(|c| c.id() != el.id()).collect(),
                Combinator::Child => el
                    .children()
                    .filter_map(ElementRef::wrap)
                    .filter(|c| step_sel.matches(c))
                    .collect(),
                Combinator::AdjacentSibling => el
                    .next_siblings()
                    .filter_map(ElementRef::wrap)
                    .next()
                    .into_iter()
                    .filter(|c| step_sel.matches(c))
                    .collect(),
                Combinator::GeneralSibling => el
                    .next_siblings()
                    .filter_map(ElementRef::wrap)
                    .filter(|c| step_sel.matches(c))
                    .collect(),
            };

            for cand in candidates {
                if matches_pseudos(cand, &step.pseudos) && seen.insert(cand.id()) {
                    next.push(cand);
                }
            }
        }
        for op in &step.index_ops {
            next = apply_index_op(next, op);
        }
        current = next;
        if current.is_empty() {
            break;
        }
    }

    Ok(current)
}

fn parse_css_or_star(css: &str) -> Result<Selector, RuleEngineError> {
    let target = if css.trim().is_empty() { "*" } else { css.trim() };
    Selector::parse(target).map_err(|e| RuleEngineError::InvalidSelector {
        selector: target.to_string(),
        reason: format!("{e:?}"),
    })
}

fn matches_pseudos(el: ElementRef<'_>, pseudos: &[PseudoFilter]) -> bool {
    for pseudo in pseudos {
        match pseudo {
            PseudoFilter::Contains(needle) => {
                if !element_full_text(el).contains(needle.as_str()) {
                    return false;
                }
            }
            PseudoFilter::ContainsOwn(needle) => {
                if !element_own_text(el).contains(needle.as_str()) {
                    return false;
                }
            }
        }
    }
    true
}

fn parse_combinator_steps(selector: &str) -> Result<Vec<SelectorStep>, RuleEngineError> {
    let mut raw_tokens: Vec<(Option<Combinator>, String)> = Vec::new();
    let mut buf = String::new();
    let mut pending_comb: Option<Combinator> = None;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<char> = None;

    let mut chars = selector.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            buf.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                buf.push(ch);
            }
            '(' => {
                paren_depth += 1;
                buf.push(ch);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                buf.push(ch);
            }
            '[' => {
                bracket_depth += 1;
                buf.push(ch);
            }
            ']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                buf.push(ch);
            }
            '>' | '+' | '~' if paren_depth == 0 && bracket_depth == 0 => {
                if !buf.trim().is_empty() {
                    raw_tokens.push((pending_comb.take(), buf.trim().to_string()));
                    buf.clear();
                }
                pending_comb = Some(match ch {
                    '>' => Combinator::Child,
                    '+' => Combinator::AdjacentSibling,
                    '~' => Combinator::GeneralSibling,
                    _ => unreachable!(),
                });
            }
            c if c.is_whitespace() && paren_depth == 0 && bracket_depth == 0 => {
                if !buf.trim().is_empty() {
                    raw_tokens.push((pending_comb.take(), buf.trim().to_string()));
                    buf.clear();
                    if pending_comb.is_none() {
                        pending_comb = Some(Combinator::Descendant);
                    }
                }
            }
            _ => buf.push(ch),
        }
    }
    if !buf.trim().is_empty() {
        raw_tokens.push((pending_comb.take(), buf.trim().to_string()));
    }

    raw_tokens
        .into_iter()
        .map(|(comb, compound)| {
            let (css_with_idx, pseudos) = strip_contains_pseudos(&compound)?;
            let (css_clean, index_ops) = extract_index_ops(&css_with_idx);
            Ok(SelectorStep {
                combinator: comb,
                css: css_clean.to_string(),
                pseudos,
                index_ops,
            })
        })
        .collect()
}

fn strip_contains_pseudos(compound: &str) -> Result<(String, Vec<PseudoFilter>), RuleEngineError> {
    let mut css = String::with_capacity(compound.len());
    let mut pseudos = Vec::new();
    let mut rest = compound;

    while !rest.is_empty() {
        let next_contains = rest.find(":contains(");
        let next_own = rest.find(":containsOwn(");
        let (idx, is_own, prefix_len) = match (next_contains, next_own) {
            (Some(a), Some(b)) if a <= b => (a, false, ":contains(".len()),
            (Some(_), Some(b)) => (b, true, ":containsOwn(".len()),
            (Some(a), None) => (a, false, ":contains(".len()),
            (None, Some(b)) => (b, true, ":containsOwn(".len()),
            (None, None) => {
                css.push_str(rest);
                break;
            }
        };

        css.push_str(&rest[..idx]);
        let after_open = &rest[idx + prefix_len..];
        let close_pos = find_matching_paren(after_open).ok_or_else(|| {
            RuleEngineError::InvalidSelector {
                selector: compound.to_string(),
                reason: "Unclosed :contains() pseudo-selector".into(),
            }
        })?;
        let raw_arg = after_open[..close_pos].trim();
        let unquoted = strip_matching_quotes(raw_arg).to_string();
        if is_own {
            pseudos.push(PseudoFilter::ContainsOwn(unquoted));
        } else {
            pseudos.push(PseudoFilter::Contains(unquoted));
        }
        rest = &after_open[close_pos + 1..];
    }

    Ok((css, pseudos))
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    for (idx, ch) in s.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn extract_attr(el: ElementRef<'_>, attr: Option<&str>) -> String {
    match attr.unwrap_or("text") {
        "text" => element_full_text(el).trim().to_string(),
        "textNodes" => el
            .children()
            .filter_map(|child| match child.value() {
                Node::Text(t) => {
                    let s = t.text.trim();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "ownText" => element_own_text(el).trim().to_string(),
        "html" => el.inner_html().trim().to_string(),
        "outerHtml" => el.html().trim().to_string(),
        "href" => el
            .value()
            .attr("href")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        "src" => el
            .value()
            .attr("src")
            .or_else(|| el.value().attr("data-src"))
            .or_else(|| el.value().attr("data-original"))
            .or_else(|| el.value().attr("data-lazy-src"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        other => el
            .value()
            .attr(other)
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
    }
}

fn element_full_text(el: ElementRef<'_>) -> String {
    el.text().collect::<Vec<_>>().join("")
}

fn element_own_text(el: ElementRef<'_>) -> String {
    el.children()
        .filter_map(|child| match child.value() {
            Node::Text(t) => Some(t.text.as_ref()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn split_outside<'a>(input: &'a str, sep: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let bytes = input.as_bytes();
    let sep_bytes = sep.as_bytes();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ if paren_depth == 0
                && bracket_depth == 0
                && bytes[i..].starts_with(sep_bytes) =>
            {
                parts.push(&input[start..i]);
                i += sep_bytes.len();
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&input[start..]);
    parts
}

fn find_outside(input: &str, needle: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let needle_bytes = needle.as_bytes();
    let mut i = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ if paren_depth == 0
                && bracket_depth == 0
                && bytes[i..].starts_with(needle_bytes) =>
            {
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}
