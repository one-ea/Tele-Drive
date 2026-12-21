//! Line-based three-way text merge for offline synchronization conflicts.
//!
//! The merge is intentionally conservative: only UTF-8 text files within a
//! bounded size are considered, and any overlapping edits or ambiguous
//! insertion boundaries return `None` so callers preserve both conflict copies.

use serde_json::{Map, Value};

/// Maximum byte size accepted for each merge input.
pub const MAX_MERGE_BYTES: usize = 2 * 1024 * 1024;
/// Maximum line count accepted for each merge input.
pub const MAX_MERGE_LINES: usize = 4000;

/// Successful three-way merge together with the strategy that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreeWayMerge {
    /// Merged file bytes.
    pub bytes: Vec<u8>,
    /// Strategy marker recorded in synchronization events.
    pub strategy: &'static str,
}

/// Try structured JSON object merging first, then fall back to line-based
/// UTF-8 text merging.
pub fn merge_three_way(base: &[u8], local: &[u8], remote: &[u8]) -> Option<ThreeWayMerge> {
    if let Some(bytes) = merge_json_three_way(base, local, remote) {
        return Some(ThreeWayMerge {
            bytes,
            strategy: "three_way_json_merge",
        });
    }
    if let Some(bytes) = merge_yaml_three_way(base, local, remote) {
        return Some(ThreeWayMerge {
            bytes,
            strategy: "three_way_yaml_merge",
        });
    }
    if let Some(bytes) = merge_xml_three_way(base, local, remote) {
        return Some(ThreeWayMerge {
            bytes,
            strategy: "three_way_xml_merge",
        });
    }
    merge_text_three_way(base, local, remote).map(|bytes| ThreeWayMerge {
        bytes,
        strategy: "three_way_line_merge",
    })
}

/// Merge three YAML mappings key by key relative to a common base.
///
/// Uses the same conservative recursive rules as JSON object merging:
/// identical edits are deduplicated, one-sided changes/deletions apply, nested
/// mappings recurse, and conflicting scalar/sequence edits or deletion versus
/// modification return `None`. Non-mapping YAML, invalid YAML, non-string keys,
/// oversized inputs, or binary data return `None`.
pub fn merge_yaml_three_way(base: &[u8], local: &[u8], remote: &[u8]) -> Option<Vec<u8>> {
    if base.len() > MAX_MERGE_BYTES
        || local.len() > MAX_MERGE_BYTES
        || remote.len() > MAX_MERGE_BYTES
        || base.contains(&0)
        || local.contains(&0)
        || remote.contains(&0)
    {
        return None;
    }
    let base: Value = serde_yaml::from_slice(base).ok()?;
    let local: Value = serde_yaml::from_slice(local).ok()?;
    let remote: Value = serde_yaml::from_slice(remote).ok()?;
    let base_object = base.as_object()?;
    let local_object = local.as_object()?;
    let remote_object = remote.as_object()?;
    let merged = merge_json_objects(Some(base_object), local_object, remote_object)?;
    serde_yaml::to_string(&Value::Object(merged))
        .ok()
        .map(String::into_bytes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct XmlNode {
    name: String,
    attributes: std::collections::BTreeMap<String, String>,
    text: Option<String>,
    children: Vec<XmlNode>,
}

fn xml_from_element(element: &xmltree::Element) -> Option<XmlNode> {
    let attributes = element
        .attributes
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let mut text: Option<String> = None;
    let mut children = Vec::new();
    for child in &element.children {
        match child {
            xmltree::XMLNode::Text(value) | xmltree::XMLNode::CData(value) => {
                if value.trim().is_empty() {
                    continue;
                }
                if !children.is_empty() {
                    return None;
                }
                match &mut text {
                    Some(existing) => existing.push_str(value),
                    None => text = Some(value.clone()),
                }
            }
            xmltree::XMLNode::Element(child) => {
                if text.as_ref().is_some_and(|value| !value.trim().is_empty()) {
                    return None;
                }
                children.push(xml_from_element(child)?);
            }
            xmltree::XMLNode::Comment(_) | xmltree::XMLNode::ProcessingInstruction(_, _) => {
                return None;
            }
        }
    }
    if text.as_ref().is_some_and(|value| value.trim().is_empty()) {
        text = None;
    }
    Some(XmlNode {
        name: element.name.clone(),
        attributes,
        text,
        children,
    })
}

fn xml_identity(node: &XmlNode) -> Option<&str> {
    ["id", "key", "xml:id"]
        .iter()
        .find_map(|name| node.attributes.get(*name).map(String::as_str))
}

fn merge_xml_scalar(
    base: Option<&String>,
    local: Option<&String>,
    remote: Option<&String>,
) -> Option<Option<String>> {
    if local == remote {
        return Some(local.cloned());
    }
    if local == base {
        return Some(remote.cloned());
    }
    if remote == base {
        return Some(local.cloned());
    }
    None
}

fn merge_xml_attributes(
    base: Option<&std::collections::BTreeMap<String, String>>,
    local: &std::collections::BTreeMap<String, String>,
    remote: &std::collections::BTreeMap<String, String>,
) -> Option<std::collections::BTreeMap<String, String>> {
    let mut keys = std::collections::BTreeSet::new();
    if let Some(base) = base {
        keys.extend(base.keys().cloned());
    }
    keys.extend(local.keys().cloned());
    keys.extend(remote.keys().cloned());
    let mut result = std::collections::BTreeMap::new();
    for key in keys {
        let merged = merge_xml_scalar(
            base.and_then(|values| values.get(&key)),
            local.get(&key),
            remote.get(&key),
        )?;
        if let Some(value) = merged {
            result.insert(key, value);
        }
    }
    Some(result)
}

fn merge_xml_children(
    base: Option<&[XmlNode]>,
    local: &[XmlNode],
    remote: &[XmlNode],
) -> Option<Vec<XmlNode>> {
    if local == remote {
        return Some(local.to_vec());
    }
    if base == Some(local) {
        return Some(remote.to_vec());
    }
    if base == Some(remote) {
        return Some(local.to_vec());
    }
    let all_identified = base.is_none_or(|base| {
        base.iter()
            .chain(local)
            .chain(remote)
            .all(|node| xml_identity(node).is_some())
    });
    if all_identified {
        let mut keys = std::collections::BTreeSet::new();
        let mut base_map = std::collections::BTreeMap::new();
        let mut local_map = std::collections::BTreeMap::new();
        let mut remote_map = std::collections::BTreeMap::new();
        if let Some(base) = base {
            for node in base {
                let key = (node.name.clone(), xml_identity(node)?.to_string());
                if base_map.insert(key.clone(), node).is_some() {
                    return None;
                }
                keys.insert(key);
            }
        }
        for node in local {
            let key = (node.name.clone(), xml_identity(node)?.to_string());
            if local_map.insert(key.clone(), node).is_some() {
                return None;
            }
            keys.insert(key);
        }
        for node in remote {
            let key = (node.name.clone(), xml_identity(node)?.to_string());
            if remote_map.insert(key.clone(), node).is_some() {
                return None;
            }
            keys.insert(key);
        }
        let mut ordered: Vec<(String, String)> = local
            .iter()
            .filter_map(|node| Some((node.name.clone(), xml_identity(node)?.to_string())))
            .collect();
        for node in remote {
            let key = (node.name.clone(), xml_identity(node)?.to_string());
            if !ordered.contains(&key) {
                ordered.push(key);
            }
        }
        let mut result = Vec::new();
        for key in ordered {
            let base_node = base_map.get(&key).copied();
            let local_node = local_map.get(&key).copied();
            let remote_node = remote_map.get(&key).copied();
            if local_node == remote_node {
                if let Some(node) = local_node {
                    result.push(node.clone());
                }
                continue;
            }
            if local_node == base_node {
                if let Some(node) = remote_node {
                    result.push(node.clone());
                }
                continue;
            }
            if remote_node == base_node {
                if let Some(node) = local_node {
                    result.push(node.clone());
                }
                continue;
            }
            match (local_node, remote_node) {
                (Some(local_node), Some(remote_node)) => {
                    result.push(merge_xml_node(base_node, local_node, remote_node)?);
                }
                _ => return None,
            }
        }
        return Some(result);
    }
    let base = base?;
    if base.len() != local.len() || base.len() != remote.len() {
        return None;
    }
    let mut result = Vec::with_capacity(local.len());
    for ((base_node, local_node), remote_node) in base.iter().zip(local).zip(remote) {
        result.push(merge_xml_node(Some(base_node), local_node, remote_node)?);
    }
    Some(result)
}

fn merge_xml_node(base: Option<&XmlNode>, local: &XmlNode, remote: &XmlNode) -> Option<XmlNode> {
    if local == remote {
        return Some(local.clone());
    }
    if base == Some(local) {
        return Some(remote.clone());
    }
    if base == Some(remote) {
        return Some(local.clone());
    }
    if local.name != remote.name
        || base.is_some_and(|base| base.name != local.name)
        || local.text.is_some() && !local.children.is_empty()
        || remote.text.is_some() && !remote.children.is_empty()
        || local.text.is_some() != remote.text.is_some()
        || local.children.is_empty() != remote.children.is_empty()
    {
        return None;
    }
    let base_text = base.and_then(|node| node.text.as_ref());
    let text = merge_xml_scalar(base_text, local.text.as_ref(), remote.text.as_ref())?;
    let base_attributes = base.map(|node| &node.attributes);
    let attributes = merge_xml_attributes(base_attributes, &local.attributes, &remote.attributes)?;
    let base_children = base.map(|node| node.children.as_slice());
    let children = if !local.children.is_empty() {
        merge_xml_children(base_children, &local.children, &remote.children)?
    } else {
        Vec::new()
    };
    Some(XmlNode {
        name: local.name.clone(),
        attributes,
        text,
        children,
    })
}

fn xml_into_element(node: &XmlNode) -> xmltree::Element {
    let mut element = xmltree::Element::new(node.name.as_str());
    for (name, value) in &node.attributes {
        element.attributes.insert(name.clone(), value.clone());
    }
    if let Some(text) = &node.text {
        element.children.push(xmltree::XMLNode::Text(text.clone()));
    }
    for child in &node.children {
        element
            .children
            .push(xmltree::XMLNode::Element(xml_into_element(child)));
    }
    element
}

/// Merge three XML documents tree-wise relative to a common base.
///
/// Only conservative structural edits are accepted: elements match by name
/// (and `id`/`key`/`xml:id` when present), attributes merge key by key, nested
/// elements recurse, and single-sided changes or deletions apply. Conflicting
/// edits, mixed content, comments/processing instructions, non-UTF-8,
/// oversized or malformed inputs return `None` so callers fall back to line
/// merge or conflict preservation.
pub fn merge_xml_three_way(base: &[u8], local: &[u8], remote: &[u8]) -> Option<Vec<u8>> {
    if base.len() > MAX_MERGE_BYTES
        || local.len() > MAX_MERGE_BYTES
        || remote.len() > MAX_MERGE_BYTES
        || base.contains(&0)
        || local.contains(&0)
        || remote.contains(&0)
    {
        return None;
    }
    let starts_with_markup = |bytes: &[u8]| {
        bytes
            .iter()
            .find(|byte| !byte.is_ascii_whitespace())
            .is_some_and(|byte| *byte == b'<')
    };
    if !starts_with_markup(base) || !starts_with_markup(local) || !starts_with_markup(remote) {
        return None;
    }
    let base = xmltree::Element::parse(base).ok()?;
    let local = xmltree::Element::parse(local).ok()?;
    let remote = xmltree::Element::parse(remote).ok()?;
    let base = xml_from_element(&base)?;
    let local = xml_from_element(&local)?;
    let remote = xml_from_element(&remote)?;
    if local.name != remote.name || base.name != local.name {
        return None;
    }
    let merged = merge_xml_node(Some(&base), &local, &remote)?;
    let element = xml_into_element(&merged);
    let mut output = Vec::new();
    let config = xmltree::EmitterConfig::new().perform_indent(true);
    element.write_with_config(&mut output, config).ok()?;
    Some(output)
}

/// Merge three JSON objects key by key relative to a common base.
///
/// Identical changes on both sides are deduplicated, a change on one side is
/// applied when the other side left the key unchanged (including deletions),
/// and nested objects are merged recursively. Conflicting scalar or array
/// edits, deletion versus modification, non-object roots, invalid JSON, or
/// oversized inputs return `None`.
pub fn merge_json_three_way(base: &[u8], local: &[u8], remote: &[u8]) -> Option<Vec<u8>> {
    if base.len() > MAX_MERGE_BYTES
        || local.len() > MAX_MERGE_BYTES
        || remote.len() > MAX_MERGE_BYTES
        || base.contains(&0)
        || local.contains(&0)
        || remote.contains(&0)
    {
        return None;
    }
    let base: Value = serde_json::from_slice(base).ok()?;
    let local: Value = serde_json::from_slice(local).ok()?;
    let remote: Value = serde_json::from_slice(remote).ok()?;
    let base_object = base.as_object()?;
    let local_object = local.as_object()?;
    let remote_object = remote.as_object()?;
    let merged = merge_json_objects(Some(base_object), local_object, remote_object)?;
    serde_json::to_vec(&Value::Object(merged)).ok()
}

fn merge_json_objects(
    base: Option<&Map<String, Value>>,
    local: &Map<String, Value>,
    remote: &Map<String, Value>,
) -> Option<Map<String, Value>> {
    let mut keys = std::collections::BTreeSet::new();
    if let Some(base) = base {
        keys.extend(base.keys().cloned());
    }
    keys.extend(local.keys().cloned());
    keys.extend(remote.keys().cloned());
    let mut result = Map::new();
    for key in keys {
        let base_value = base.and_then(|object| object.get(&key));
        let local_value = local.get(&key);
        let remote_value = remote.get(&key);
        if let Some(value) = merge_json_entry(base_value, local_value, remote_value)? {
            result.insert(key, value);
        }
    }
    Some(result)
}

fn merge_json_entry(
    base: Option<&Value>,
    local: Option<&Value>,
    remote: Option<&Value>,
) -> Option<Option<Value>> {
    if local == remote {
        return Some(local.cloned());
    }
    if local == base {
        return Some(remote.cloned());
    }
    if remote == base {
        return Some(local.cloned());
    }
    match (local, remote) {
        (Some(Value::Object(local_object)), Some(Value::Object(remote_object))) => {
            let base_object = match base {
                None => None,
                Some(Value::Object(object)) => Some(object),
                Some(_) => return None,
            };
            merge_json_objects(base_object, local_object, remote_object)
                .map(|object| Some(Value::Object(object)))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    start: usize,
    end: usize,
    lines: Vec<String>,
}

fn diff_changes(base: &[&str], changed: &[&str]) -> Vec<Change> {
    let mut prefix = 0;
    while prefix < base.len() && prefix < changed.len() && base[prefix] == changed[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < base.len().saturating_sub(prefix)
        && suffix < changed.len().saturating_sub(prefix)
        && base[base.len() - 1 - suffix] == changed[changed.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let base_mid = &base[prefix..base.len() - suffix];
    let changed_mid = &changed[prefix..changed.len() - suffix];
    if base_mid.is_empty() && changed_mid.is_empty() {
        return Vec::new();
    }
    let m = base_mid.len();
    let n = changed_mid.len();
    let mut table = vec![vec![0_u32; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            table[i][j] = if base_mid[i] == changed_mid[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut changes = Vec::new();
    let mut i = 0_usize;
    let mut j = 0_usize;
    let mut active: Option<Change> = None;
    let flush = |active: &mut Option<Change>, changes: &mut Vec<Change>| {
        if let Some(change) = active.take() {
            changes.push(change);
        }
    };
    while i < m || j < n {
        if i < m && j < n && base_mid[i] == changed_mid[j] {
            flush(&mut active, &mut changes);
            i += 1;
            j += 1;
        } else if j >= n || (i < m && table[i + 1][j] >= table[i][j + 1]) {
            let change = active.get_or_insert_with(|| Change {
                start: prefix + i,
                end: prefix + i,
                lines: Vec::new(),
            });
            change.end = prefix + i + 1;
            i += 1;
        } else {
            let change = active.get_or_insert_with(|| Change {
                start: prefix + i,
                end: prefix + i,
                lines: Vec::new(),
            });
            change.lines.push(changed_mid[j].to_string());
            j += 1;
        }
    }
    flush(&mut active, &mut changes);
    changes
}

fn changes_overlap(left: &Change, right: &Change) -> bool {
    let left_insertion = left.start == left.end;
    let right_insertion = right.start == right.end;
    match (left_insertion, right_insertion) {
        (false, false) => left.start < right.end && right.start < left.end,
        (true, true) => left.start == right.start,
        (true, false) => right.start <= left.start && left.start <= right.end,
        (false, true) => left.start <= right.start && right.start <= left.end,
    }
}

/// Merge two edits relative to a common base using line-based diff hunks.
///
/// Returns `Some(merged_bytes)` only for a clean non-overlapping merge of
/// valid UTF-8 text files within the configured bounds. Identical edits made
/// on both sides are applied once. Overlapping edits, ambiguous insertions,
/// binary data, invalid UTF-8, or oversized inputs return `None`.
pub fn merge_text_three_way(base: &[u8], local: &[u8], remote: &[u8]) -> Option<Vec<u8>> {
    if base.len() > MAX_MERGE_BYTES
        || local.len() > MAX_MERGE_BYTES
        || remote.len() > MAX_MERGE_BYTES
        || base.contains(&0)
        || local.contains(&0)
        || remote.contains(&0)
    {
        return None;
    }
    let base = std::str::from_utf8(base).ok()?;
    let local = std::str::from_utf8(local).ok()?;
    let remote = std::str::from_utf8(remote).ok()?;
    let base_lines: Vec<&str> = base.split_inclusive('\n').collect();
    let local_lines: Vec<&str> = local.split_inclusive('\n').collect();
    let remote_lines: Vec<&str> = remote.split_inclusive('\n').collect();
    if base_lines.len() > MAX_MERGE_LINES
        || local_lines.len() > MAX_MERGE_LINES
        || remote_lines.len() > MAX_MERGE_LINES
    {
        return None;
    }
    let local_changes = diff_changes(&base_lines, &local_lines);
    let remote_changes = diff_changes(&base_lines, &remote_lines);
    let mut all: Vec<&Change> = local_changes.iter().chain(remote_changes.iter()).collect();
    all.sort_by_key(|change| (change.start, change.end));
    let mut selected: Vec<&Change> = Vec::new();
    for change in all {
        if selected.contains(&change) {
            continue;
        }
        if selected
            .iter()
            .any(|existing| changes_overlap(existing, change))
        {
            return None;
        }
        selected.push(change);
    }
    let mut merged = Vec::new();
    let mut position = 0_usize;
    for change in selected {
        if change.start < position || change.end < change.start || change.end > base_lines.len() {
            return None;
        }
        merged.extend(base_lines[position..change.start].iter().copied());
        merged.extend(change.lines.iter().map(String::as_str));
        position = change.end;
    }
    merged.extend(base_lines[position..].iter().copied());
    let mut result = String::new();
    for line in merged {
        result.push_str(line);
    }
    Some(result.into_bytes())
}
