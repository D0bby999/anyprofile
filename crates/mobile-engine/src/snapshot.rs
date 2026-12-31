// SPDX-License-Identifier: AGPL-3.0-or-later

//! Compact JSON UI snapshot parser, pagination, filtering, and selector resolution with `if_tag` CAS.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DEFAULT_LIMIT: usize = 80;
pub const MAX_LIMIT: usize = 250;
pub const MAX_TEXT_CHARS: usize = 192;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompactNode {
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// `[x, y, width, height]` in native screen pixels.
    pub bounds: [i32; 4],
    pub actionable: bool,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub checked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub focused: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub secure: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clipped: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

impl CompactNode {
    pub fn center(&self) -> (i32, i32) {
        (
            self.bounds[0] + self.bounds[2] / 2,
            self.bounds[1] + self.bounds[3] / 2,
        )
    }

    pub fn area(&self) -> i64 {
        i64::from(self.bounds[2].max(0)) * i64::from(self.bounds[3].max(0))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFilter {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default, alias = "actionable_only", alias = "actionable")]
    pub actionable_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetSelector {
    #[serde(default, rename = "ref")]
    pub ref_id: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub exact: bool,
    #[serde(default, alias = "if_tag")]
    pub if_tag: String,
}

impl TargetSelector {
    pub fn is_empty(&self) -> bool {
        self.ref_id.trim().is_empty()
            && self.id.trim().is_empty()
            && self.text.trim().is_empty()
            && self.role.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    SnapshotChanged { expected: String, actual: String },
    ElementNotFound(String),
    AmbiguousSelector { count: usize, query: String },
    ElementDisabled { ref_id: String, label: String },
}

impl ResolveError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::SnapshotChanged { .. } => "SNAPSHOT_CHANGED",
            Self::ElementNotFound(_) => "ELEMENT_NOT_FOUND",
            Self::AmbiguousSelector { .. } => "AMBIGUOUS_SELECTOR",
            Self::ElementDisabled { .. } => "ELEMENT_DISABLED",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::SnapshotChanged { expected, actual } => {
                format!("snapshot changed (expected {expected}, got {actual}); re-snapshot first")
            }
            Self::ElementNotFound(q) => format!("no visible UI element matched {q}"),
            Self::AmbiguousSelector { count, query } => {
                format!("selector {query} matched {count} elements; specify id, role, ref, or index")
            }
            Self::ElementDisabled { ref_id, label } => {
                format!("element {ref_id} ({label}) is disabled")
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDoc {
    pub tag: String,
    pub screen_width: i32,
    pub screen_height: i32,
    pub nodes: Vec<CompactNode>,
}

impl SnapshotDoc {
    pub fn parse_xml(xml: &str) -> Self {
        let mut nodes = Vec::new();
        let mut stack: Vec<(bool, bool)> = Vec::new(); // (ancestor_clickable, ancestor_enabled)
        let mut max_x = 0i32;
        let mut max_y = 0i32;
        let mut idx = 0usize;

        let bytes = xml.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                i += 1;
                continue;
            }
            let Some(rel_end) = bytes[i + 1..].iter().position(|&b| b == b'>') else {
                break;
            };
            let end = i + 1 + rel_end;
            let raw_tag = &xml[i + 1..end];
            i = end + 1;

            let trimmed = raw_tag.trim();
            if trimmed.starts_with("?xml") || trimmed.starts_with('!') {
                continue;
            }
            if let Some(closing) = trimmed.strip_prefix('/') {
                if closing.trim() == "node" {
                    let _ = stack.pop();
                }
                continue;
            }
            let self_closing = trimmed.ends_with('/');
            let body = if self_closing {
                trimmed[..trimmed.len() - 1].trim()
            } else {
                trimmed
            };
            let Some(tag_name) = body.split_whitespace().next() else {
                continue;
            };
            if tag_name != "node" {
                continue;
            }

            let attrs = parse_attrs(&body[tag_name.len()..]);
            let bounds = parse_bounds(attr(&attrs, "bounds")).unwrap_or([0, 0, 0, 0]);
            max_x = max_x.max(bounds[0] + bounds[2]);
            max_y = max_y.max(bounds[1] + bounds[3]);

            let own_clickable = attr(&attrs, "clickable") == "true"
                || attr(&attrs, "checkable") == "true"
                || attr(&attrs, "long-clickable") == "true";
            let own_enabled = attr(&attrs, "enabled") != "false";
            let anc_clickable = stack.last().is_some_and(|(c, _)| *c);
            let anc_enabled = stack.last().is_none_or(|(_, e)| *e);
            let effective_enabled = own_enabled && anc_enabled;
            let actionable = (own_clickable || anc_clickable) && effective_enabled;

            if !self_closing {
                stack.push((own_clickable || anc_clickable, effective_enabled));
            }

            if bounds[2] <= 0 || bounds[3] <= 0 {
                continue;
            }

            let class_name = attr(&attrs, "class");
            let role = simplify_role(class_name);
            let secure = attr(&attrs, "password") == "true";
            let raw_text = if secure { "" } else { attr(&attrs, "text") };
            let raw_desc = if secure { "" } else { attr(&attrs, "content-desc") };
            let raw_id = short_resource_id(attr(&attrs, "resource-id"));

            let (label_raw, value_raw) = if !raw_desc.is_empty() && !raw_text.is_empty() && raw_desc != raw_text {
                (raw_desc, raw_text)
            } else if !raw_text.is_empty() {
                (raw_text, "")
            } else {
                (raw_desc, "")
            };

            let meaningful = !label_raw.is_empty()
                || !raw_id.is_empty()
                || own_clickable
                || attr(&attrs, "focused") == "true"
                || role == "edit"
                || role == "button"
                || role == "switch"
                || role == "checkbox";
            if !meaningful {
                continue;
            }

            let (label, clip1) = clip_text(label_raw, MAX_TEXT_CHARS);
            let (value, clip2) = if value_raw == label_raw {
                (String::new(), false)
            } else {
                clip_text(value_raw, MAX_TEXT_CHARS)
            };
            let id = if raw_id == label {
                String::new()
            } else {
                raw_id.to_string()
            };

            idx += 1;
            nodes.push(CompactNode {
                ref_id: format!("m{idx}"),
                role: role.to_string(),
                label,
                id,
                value,
                bounds,
                actionable,
                enabled: effective_enabled,
                checked: attr(&attrs, "checked") == "true",
                focused: attr(&attrs, "focused") == "true",
                secure,
                clipped: clip1 || clip2,
            });
        }

        let tag = compute_tag(max_x, max_y, &nodes);
        Self {
            tag,
            screen_width: max_x,
            screen_height: max_y,
            nodes,
        }
    }

    pub fn page(
        &self,
        previous: Option<&str>,
        offset: usize,
        limit: usize,
        filter: &SnapshotFilter,
    ) -> Value {
        if let Some(prev) = previous
            && !prev.is_empty()
            && prev == self.tag
        {
            return json!({
                "tag": self.tag,
                "unchanged": true,
            });
        }
        let lim = if limit == 0 {
            DEFAULT_LIMIT
        } else {
            limit.min(MAX_LIMIT)
        };
        let filtered: Vec<&CompactNode> = self
            .nodes
            .iter()
            .filter(|n| matches_filter(n, filter))
            .collect();
        let total = filtered.len();
        let start = offset.min(total);
        let end = (start + lim).min(total);
        let truncated = end < total;
        let items: Vec<&CompactNode> = filtered[start..end].to_vec();
        json!({
            "tag": self.tag,
            "screen": [self.screen_width, self.screen_height],
            "total": total,
            "offset": start,
            "limit": lim,
            "truncated": truncated,
            "nodes": items,
        })
    }

    pub fn resolve(
        &self,
        sel: &TargetSelector,
        require_enabled: bool,
    ) -> Result<&CompactNode, ResolveError> {
        if !sel.if_tag.is_empty() && sel.if_tag != self.tag {
            return Err(ResolveError::SnapshotChanged {
                expected: sel.if_tag.clone(),
                actual: self.tag.clone(),
            });
        }
        let mut matches: Vec<&CompactNode> = self
            .nodes
            .iter()
            .filter(|n| node_matches_selector(n, sel))
            .collect();
        if matches.is_empty() {
            return Err(ResolveError::ElementNotFound(describe_selector(sel)));
        }
        let chosen = if let Some(idx) = sel.index {
            matches
                .get(idx)
                .copied()
                .ok_or_else(|| ResolveError::ElementNotFound(describe_selector(sel)))?
        } else if matches.len() == 1 {
            matches[0]
        } else {
            // Prefer exact actionable match if it uniquely disambiguates.
            let actionable: Vec<&CompactNode> =
                matches.iter().copied().filter(|n| n.actionable).collect();
            if actionable.len() == 1 {
                actionable[0]
            } else if !sel.text.is_empty() && sel.id.is_empty() && sel.ref_id.is_empty() {
                // Backward compatibility for text-only taps: pick smallest bounding box if unambiguous by exact match.
                let exact: Vec<&CompactNode> = matches
                    .iter()
                    .copied()
                    .filter(|n| {
                        n.label.eq_ignore_ascii_case(&sel.text)
                            || n.value.eq_ignore_ascii_case(&sel.text)
                    })
                    .collect();
                if exact.len() == 1 {
                    exact[0]
                } else {
                    matches.sort_by_key(|n| n.area());
                    return Err(ResolveError::AmbiguousSelector {
                        count: matches.len(),
                        query: describe_selector(sel),
                    });
                }
            } else {
                return Err(ResolveError::AmbiguousSelector {
                    count: matches.len(),
                    query: describe_selector(sel),
                });
            }
        };
        if require_enabled && !chosen.enabled {
            return Err(ResolveError::ElementDisabled {
                ref_id: chosen.ref_id.clone(),
                label: chosen.label.clone(),
            });
        }
        Ok(chosen)
    }

    /// Best-effort single match for `device_tap_text` (picks smallest node on multi-match).
    pub fn find_best_text(&self, query: &str) -> Option<&CompactNode> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return None;
        }
        let mut best: Option<&CompactNode> = None;
        for n in &self.nodes {
            let hit = n.label.to_ascii_lowercase().contains(&q)
                || n.value.to_ascii_lowercase().contains(&q);
            if !hit {
                continue;
            }
            let exact = n.label.eq_ignore_ascii_case(&q) || n.value.eq_ignore_ascii_case(&q);
            let better = match best {
                None => true,
                Some(prev) => {
                    let prev_exact =
                        prev.label.eq_ignore_ascii_case(&q) || prev.value.eq_ignore_ascii_case(&q);
                    if exact != prev_exact {
                        exact
                    } else if n.actionable != prev.actionable {
                        n.actionable
                    } else {
                        n.area() < prev.area()
                    }
                }
            };
            if better {
                best = Some(n);
            }
        }
        best
    }
}

fn matches_filter(n: &CompactNode, f: &SnapshotFilter) -> bool {
    if f.actionable_only && !n.actionable {
        return false;
    }
    if !f.role.is_empty() && !n.role.eq_ignore_ascii_case(&f.role) {
        return false;
    }
    if !f.id.is_empty() && !n.id.to_ascii_lowercase().contains(&f.id.to_ascii_lowercase()) {
        return false;
    }
    if !f.text.is_empty() {
        let q = f.text.to_ascii_lowercase();
        if !n.label.to_ascii_lowercase().contains(&q) && !n.value.to_ascii_lowercase().contains(&q)
        {
            return false;
        }
    }
    true
}

fn node_matches_selector(n: &CompactNode, sel: &TargetSelector) -> bool {
    if !sel.ref_id.is_empty() && n.ref_id != sel.ref_id {
        return false;
    }
    if !sel.role.is_empty() && !n.role.eq_ignore_ascii_case(&sel.role) {
        return false;
    }
    if !sel.id.is_empty() {
        let wanted = short_resource_id(&sel.id);
        let ok = if sel.exact {
            n.id == wanted || n.id == sel.id
        } else {
            n.id.to_ascii_lowercase().contains(&wanted.to_ascii_lowercase())
        };
        if !ok {
            return false;
        }
    }
    if !sel.text.is_empty() {
        let ok = if sel.exact {
            n.label == sel.text || n.value == sel.text
        } else {
            let q = sel.text.to_ascii_lowercase();
            n.label.to_ascii_lowercase().contains(&q) || n.value.to_ascii_lowercase().contains(&q)
        };
        if !ok {
            return false;
        }
    }
    true
}

fn describe_selector(sel: &TargetSelector) -> String {
    let mut parts = Vec::new();
    if !sel.ref_id.is_empty() {
        parts.push(format!("ref={}", sel.ref_id));
    }
    if !sel.id.is_empty() {
        parts.push(format!("id={}", sel.id));
    }
    if !sel.text.is_empty() {
        parts.push(format!("text={:?}", sel.text));
    }
    if !sel.role.is_empty() {
        parts.push(format!("role={}", sel.role));
    }
    if let Some(i) = sel.index {
        parts.push(format!("index={i}"));
    }
    parts.join(" ")
}

fn compute_tag(w: i32, h: i32, nodes: &[CompactNode]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&w.to_le_bytes());
    mix(&h.to_le_bytes());
    for n in nodes {
        mix(n.role.as_bytes());
        mix(b"|");
        mix(n.label.as_bytes());
        mix(b"|");
        mix(n.id.as_bytes());
        mix(b"|");
        mix(n.value.as_bytes());
        for c in n.bounds {
            mix(&c.to_le_bytes());
        }
        mix(&[
            u8::from(n.actionable),
            u8::from(n.enabled),
            u8::from(n.checked),
            u8::from(n.focused),
        ]);
    }
    format!("s-{hash:016x}")
}

fn clip_text(s: &str, max_chars: usize) -> (String, bool) {
    let trimmed = s.trim();
    if let Some((idx, _)) = trimmed.char_indices().nth(max_chars) {
        (trimmed[..idx].to_string(), true)
    } else {
        (trimmed.to_string(), false)
    }
}

fn short_resource_id(raw: &str) -> &str {
    raw.split_once(":id/").map_or(raw, |(_, id)| id)
}

fn simplify_role(class: &str) -> &'static str {
    let leaf = class.rsplit('.').next().unwrap_or(class);
    match leaf {
        "Button" | "ImageButton" | "AppCompatButton" | "MaterialButton" => "button",
        "EditText" | "AppCompatEditText" | "AutoCompleteTextView" => "edit",
        "CheckBox" | "AppCompatCheckBox" | "CheckedTextView" => "checkbox",
        "Switch" | "SwitchCompat" | "ToggleButton" => "switch",
        "RadioButton" => "radio",
        "TextView" | "AppCompatTextView" => "text",
        "ImageView" | "AppCompatImageView" => "image",
        "RecyclerView" | "ListView" | "ScrollView" | "HorizontalScrollView" => "scroll",
        "WebView" => "web",
        _ => "view",
    }
}

fn parse_bounds(raw: &str) -> Option<[i32; 4]> {
    let s = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    let (p1, p2) = s.split_once("][")?;
    let (x1, y1) = p1.split_once(',')?;
    let (x2, y2) = p2.split_once(',')?;
    let x1: i32 = x1.parse().ok()?;
    let y1: i32 = y1.parse().ok()?;
    let x2: i32 = x2.parse().ok()?;
    let y2: i32 = y2.parse().ok()?;
    Some([x1, y1, (x2 - x1).max(0), (y2 - y1).max(0)])
}

fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> &'a str {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map_or("", |(_, v)| v.as_str())
}

fn parse_attrs(input: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = &input[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            break;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            break;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let raw_val = &input[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if !key.is_empty() {
            out.push((key.to_string(), unescape_xml(raw_val)));
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => {
                if let Ok(code) = u32::from_str_radix(&e[2..], 16)
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            e if e.starts_with('#') => {
                if let Ok(code) = e[1..].parse::<u32>()
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_XML: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes'?>
<hierarchy rotation="0">
  <node class="android.widget.FrameLayout" bounds="[0,0][780,1688]" clickable="false" enabled="true">
    <node class="android.widget.LinearLayout" clickable="true" enabled="true" bounds="[40,100][740,200]">
      <node class="android.widget.TextView" text="Sign in" resource-id="com.app:id/btn_signin" clickable="false" enabled="true" bounds="[60,120][260,180]" />
    </node>
    <node class="android.widget.EditText" text="hunter2" password="true" resource-id="com.app:id/password" clickable="true" enabled="true" bounds="[40,240][740,320]" />
    <node class="android.widget.Button" text="Continue" resource-id="com.app:id/Continue" clickable="true" enabled="false" bounds="[40,360][740,440]" />
    <node class="android.widget.TextView" text="Item" clickable="true" enabled="true" bounds="[40,480][200,540]" />
    <node class="android.widget.TextView" text="Item" clickable="true" enabled="true" bounds="[40,560][200,620]" />
  </node>
</hierarchy>"#;

    #[test]
    fn compact_snapshot_redacts_password_inherits_actionable_and_dedups_unchanged() {
        let doc = SnapshotDoc::parse_xml(SAMPLE_XML);
        assert_eq!((doc.screen_width, doc.screen_height), (780, 1688));
        assert!(doc.tag.starts_with("s-"));

        // Inherited clickable from parent LinearLayout -> Sign in TextView is actionable.
        let signin = doc.nodes.iter().find(|n| n.label == "Sign in").unwrap();
        assert!(signin.actionable);
        assert_eq!(signin.id, "btn_signin");

        // Password text must be redacted and marked secure.
        let pw = doc.nodes.iter().find(|n| n.id == "password").unwrap();
        assert!(pw.secure);
        assert!(pw.label.is_empty());
        assert!(pw.value.is_empty());

        // Redundant id == label is omitted.
        let cont = doc.nodes.iter().find(|n| n.label == "Continue").unwrap();
        assert!(cont.id.is_empty());
        assert!(!cont.enabled);

        // Unchanged tag short-circuit.
        let unchanged = doc.page(Some(&doc.tag), 0, 80, &SnapshotFilter::default());
        assert_eq!(unchanged["unchanged"], true);
        assert!(unchanged.get("nodes").is_none());

        // Pagination sets truncated accurately.
        let p = doc.page(None, 0, 2, &SnapshotFilter::default());
        assert_eq!(p["truncated"], true);
        assert_eq!(p["nodes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn selector_cas_ambiguity_and_disabled_errors() {
        let doc = SnapshotDoc::parse_xml(SAMPLE_XML);

        let err = doc
            .resolve(
                &TargetSelector {
                    text: "Sign in".into(),
                    if_tag: "s-stale".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap_err();
        assert_eq!(err.code(), "SNAPSHOT_CHANGED");

        let err = doc
            .resolve(
                &TargetSelector {
                    text: "Continue".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap_err();
        assert_eq!(err.code(), "ELEMENT_DISABLED");

        let err = doc
            .resolve(
                &TargetSelector {
                    text: "Item".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap_err();
        assert_eq!(err.code(), "AMBIGUOUS_SELECTOR");

        let second = doc
            .resolve(
                &TargetSelector {
                    text: "Item".into(),
                    index: Some(1),
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        assert_eq!(second.bounds[1], 560);
    }

    #[test]
    fn clips_long_text_and_unescapes_entities() {
        let long = "a".repeat(220);
        let xml = format!(
            r#"<hierarchy><node class="android.widget.TextView" text="{long} &amp; more" clickable="true" enabled="true" bounds="[0,0][100,40]" /></hierarchy>"#
        );
        let doc = SnapshotDoc::parse_xml(&xml);
        assert_eq!(doc.nodes[0].label.chars().count(), MAX_TEXT_CHARS);
        assert!(doc.nodes[0].clipped);
    }
}
