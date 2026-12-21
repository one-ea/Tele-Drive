use tele_drive_core::{
    merge_json_three_way, merge_text_three_way, merge_three_way, merge_xml_three_way,
    merge_yaml_three_way,
};

#[test]
fn merges_disjoint_and_adjacent_line_edits() {
    let base = b"a\nb\nc\n";
    let local = b"A\nb\nc\n";
    let remote = b"a\nb\nC\n";
    assert_eq!(
        merge_text_three_way(base, local, remote),
        Some(b"A\nb\nC\n".to_vec())
    );
    assert_eq!(
        merge_text_three_way(b"a\nb\nc\n", b"a\nB\nc\n", b"A\nb\nc\n"),
        Some(b"A\nB\nc\n".to_vec())
    );
    assert_eq!(
        merge_text_three_way(base, local, local),
        Some(local.to_vec())
    );
    assert_eq!(
        merge_text_three_way(b"a\r\nb\r\nc\r\n", b"a\r\nB\r\nc\r\n", b"a\r\nb\r\nC\r\n"),
        Some(b"a\r\nB\r\nC\r\n".to_vec())
    );
    assert_eq!(
        merge_text_three_way(b"a\nb", b"a\nb\nc", b"A\nb"),
        Some(b"A\nb\nc".to_vec())
    );
}

#[test]
fn identical_insertions_dedupe_and_conflicting_edits_return_none() {
    assert_eq!(
        merge_text_three_way(b"a\nb\n", b"a\nx\nb\n", b"a\nx\nb\n"),
        Some(b"a\nx\nb\n".to_vec())
    );
    assert_eq!(
        merge_text_three_way(b"a\nb\n", b"a\nx\nb\n", b"a\ny\nb\n"),
        None
    );
    assert_eq!(
        merge_text_three_way(b"a\nb\nc\n", b"A\nb\nc\n", b"X\nb\nc\n"),
        None
    );
    assert_eq!(
        merge_text_three_way(b"a\nb\nc\n", b"a\nx\nb\nc\n", b"a\nB\nc\n"),
        None
    );
    assert_eq!(
        merge_text_three_way(b"a\nb\n", b"a\nb\n", b"a\nb\n"),
        Some(b"a\nb\n".to_vec())
    );
}

#[test]
fn merges_json_objects_recursively_and_deduplicates_identical_edits()
-> Result<(), Box<dyn std::error::Error>> {
    let base = br#"{"title":"doc","count":1,"nested":{"a":1,"b":2},"removed":true}"#;
    let local =
        br#"{"title":"local","count":1,"nested":{"a":10,"b":2},"removed":true,"localOnly":"x"}"#;
    let remote = br#"{"title":"doc","count":2,"nested":{"a":1,"b":20},"localOnly":"x"}"#;
    let merged = merge_json_three_way(base, local, remote).ok_or("clean JSON merge")?;
    assert_eq!(
        merged,
        br#"{"count":2,"localOnly":"x","nested":{"a":10,"b":20},"title":"local"}"#.to_vec()
    );
    let combined = merge_three_way(base, local, remote).ok_or("combined merge")?;
    assert_eq!(combined.strategy, "three_way_json_merge");
    assert_eq!(combined.bytes, merged);
    // Identical edits on both sides are applied once.
    let same_local = br#"{"title":"doc","count":9,"nested":{"a":1,"b":2},"removed":true}"#;
    let same_remote = br#"{"title":"doc","count":9,"nested":{"a":1,"b":2},"removed":true}"#;
    assert_eq!(
        merge_json_three_way(base, same_local, same_remote),
        Some(br#"{"count":9,"nested":{"a":1,"b":2},"removed":true,"title":"doc"}"#.to_vec())
    );
    // Deleting a key on one side while the other side is unchanged.
    let deleted = br#"{"count":1,"nested":{"a":1,"b":2},"removed":true}"#;
    let untouched = br#"{"title":"doc","count":1,"nested":{"a":1,"b":2},"removed":true}"#;
    assert_eq!(
        merge_json_three_way(base, deleted, untouched),
        Some(deleted.to_vec())
    );
    Ok(())
}

#[test]
fn json_merge_rejects_conflicts_arrays_and_non_object_roots()
-> Result<(), Box<dyn std::error::Error>> {
    let base = br#"{"a":1,"list":[1,2],"remove":1,"nested":{"x":1}}"#;
    // Same key edited differently on both sides.
    assert_eq!(
        merge_json_three_way(
            base,
            br#"{"a":2,"list":[1,2],"remove":1,"nested":{"x":1}}"#,
            br#"{"a":3,"list":[1,2],"remove":1,"nested":{"x":1}}"#
        ),
        None
    );
    // Array edits are atomic and conflict when both differ.
    assert_eq!(
        merge_json_three_way(
            base,
            br#"{"a":1,"list":[1,3],"remove":1,"nested":{"x":1}}"#,
            br#"{"a":1,"list":[1,4],"remove":1,"nested":{"x":1}}"#
        ),
        None
    );
    // Delete versus modify conflicts.
    assert_eq!(
        merge_json_three_way(
            base,
            br#"{"a":1,"list":[1,2],"nested":{"x":1}}"#,
            br#"{"a":1,"list":[1,2],"remove":2,"nested":{"x":1}}"#
        ),
        None
    );
    // Nested object conflicts also reject.
    assert_eq!(
        merge_json_three_way(
            base,
            br#"{"a":1,"list":[1,2],"remove":1,"nested":{"x":2}}"#,
            br#"{"a":1,"list":[1,2],"remove":1,"nested":{"x":3}}"#
        ),
        None
    );
    // Non-object roots are left for the text line merge fallback.
    assert_eq!(merge_json_three_way(b"[1,2]", b"[1,3]", b"[1,4]"), None);
    assert_eq!(merge_json_three_way(b"null", b"null", b"null"), None);
    assert_eq!(merge_json_three_way(b"{bad", b"{}", b"{}"), None);
    let text = merge_three_way(b"a\nb\nc\n", b"A\nb\nc\n", b"a\nb\nC\n").ok_or("text merge")?;
    assert_eq!(text.strategy, "three_way_line_merge");
    assert_eq!(text.bytes, b"A\nb\nC\n".to_vec());
    Ok(())
}

#[test]
fn merges_yaml_mappings_recursively_and_falls_back_for_non_mappings()
-> Result<(), Box<dyn std::error::Error>> {
    let base = b"title: doc\ncount: 1\nnested:\n  a: 1\n  b: 2\n";
    let local = b"title: local\ncount: 1\nnested:\n  a: 10\n  b: 2\n";
    let remote = b"title: doc\ncount: 2\nnested:\n  a: 1\n  b: 20\n";
    let merged = merge_yaml_three_way(base, local, remote).ok_or("clean YAML merge")?;
    let merged_value: serde_json::Value = serde_yaml::from_slice(&merged)?;
    assert_eq!(
        merged_value,
        serde_json::json!({"count": 2, "nested": {"a": 10, "b": 20}, "title": "local"})
    );
    let combined = merge_three_way(base, local, remote).ok_or("combined YAML merge")?;
    assert_eq!(combined.strategy, "three_way_yaml_merge");
    assert_eq!(combined.bytes, merged);
    // Conflicting edits and deletion versus modification reject.
    assert_eq!(
        merge_yaml_three_way(
            base,
            b"title: left\ncount: 1\nnested:\n  a: 1\n  b: 2\n",
            b"title: right\ncount: 1\nnested:\n  a: 1\n  b: 2\n"
        ),
        None
    );
    assert_eq!(
        merge_yaml_three_way(
            base,
            b"count: 1\nnested:\n  a: 1\n  b: 2\n",
            b"title: changed\ncount: 1\nnested:\n  a: 1\n  b: 2\n"
        ),
        None
    );
    // Non-mapping YAML and invalid YAML return None; text merge remains available.
    assert_eq!(
        merge_yaml_three_way(b"- a\n- b\n", b"- a\n- c\n", b"- a\n- d\n"),
        None
    );
    assert_eq!(merge_yaml_three_way(b"a: [", b"a: 1\n", b"a: 2\n"), None);
    Ok(())
}

#[test]
fn merges_xml_trees_and_rejects_conflicts_and_mixed_content()
-> Result<(), Box<dyn std::error::Error>> {
    let base = b"<config version=\"1\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item><item id=\"b\">two</item></items></config>";
    let local = b"<config version=\"1\"><title>local</title><items><item id=\"a\" flag=\"new\">one</item><item id=\"b\">two</item></items></config>";
    let remote = b"<config version=\"2\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item><item id=\"b\">two-updated</item></items></config>";
    let merged = merge_xml_three_way(base, local, remote).ok_or("clean XML merge")?;
    let merged_element = xmltree::Element::parse(merged.as_slice())?;
    assert_eq!(merged_element.name, "config");
    assert_eq!(
        merged_element.attributes.get("version").map(String::as_str),
        Some("2")
    );
    assert_eq!(
        merged_element
            .get_child("title")
            .and_then(|node| node.get_text()),
        Some(std::borrow::Cow::Borrowed("local"))
    );
    let items = merged_element.get_child("items").ok_or("items")?;
    let item_a = items
        .children
        .iter()
        .filter_map(|node| node.as_element())
        .find(|node| node.attributes.get("id").map(String::as_str) == Some("a"))
        .ok_or("item a")?;
    assert_eq!(
        item_a.attributes.get("flag").map(String::as_str),
        Some("new")
    );
    let item_b = items
        .children
        .iter()
        .filter_map(|node| node.as_element())
        .find(|node| node.attributes.get("id").map(String::as_str) == Some("b"))
        .ok_or("item b")?;
    assert_eq!(item_b.get_text().as_deref(), Some("two-updated"));
    let combined = merge_three_way(base, local, remote).ok_or("combined XML merge")?;
    assert_eq!(combined.strategy, "three_way_xml_merge");
    assert_eq!(combined.bytes, merged);
    // Conflicting attribute values reject.
    assert_eq!(
        merge_xml_three_way(
            base,
            b"<config version=\"2\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item><item id=\"b\">two</item></items></config>",
            b"<config version=\"3\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item><item id=\"b\">two</item></items></config>"
        ),
        None
    );
    // One-sided deletion of an identified child applies; deletion versus modification rejects.
    let deleted = merge_xml_three_way(
        base,
        b"<config version=\"1\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item></items></config>",
        b"<config version=\"1\"><title>changed</title><items><item id=\"a\" flag=\"old\">one</item><item id=\"b\">two</item></items></config>",
    )
    .ok_or("one-sided XML child deletion")?;
    let deleted_element = xmltree::Element::parse(deleted.as_slice())?;
    assert_eq!(
        deleted_element
            .get_child("items")
            .ok_or("items")?
            .children
            .iter()
            .filter_map(|node| node.as_element())
            .count(),
        1
    );
    assert_eq!(
        merge_xml_three_way(
            base,
            b"<config version=\"1\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item></items></config>",
            b"<config version=\"1\"><title>doc</title><items><item id=\"a\" flag=\"old\">one</item><item id=\"b\">changed</item></items></config>"
        ),
        None
    );
    // Mixed content, comments and malformed XML return None.
    assert_eq!(
        merge_xml_three_way(b"<a><b>1</b></a>", b"<a><b>2</b></a>", b"<a><b>3</b></a>"),
        None
    );
    assert_eq!(
        merge_xml_three_way(
            b"<a><!-- c --><b>1</b></a>",
            b"<a><b>1</b></a>",
            b"<a><b>1</b></a>"
        ),
        None
    );
    assert_eq!(merge_xml_three_way(b"<a>", b"<a/>", b"<a/>"), None);
    Ok(())
}

#[test]
fn rejects_binary_invalid_utf8_and_oversized_inputs() {
    assert_eq!(merge_text_three_way(b"a\0b", b"a\0c", b"a\0d"), None);
    assert_eq!(
        merge_text_three_way(b"a\n", &[0xff, b'\n'], b"a\nb\n"),
        None
    );
    let huge = vec![b'a'; tele_drive_core::merge::MAX_MERGE_BYTES + 1];
    assert_eq!(merge_text_three_way(&huge, b"a\n", b"a\n"), None);
    let many_lines = "a\n".repeat(tele_drive_core::merge::MAX_MERGE_LINES + 1);
    assert_eq!(
        merge_text_three_way(many_lines.as_bytes(), b"a\n", b"a\n"),
        None
    );
}
