use std::{collections::BTreeSet, error::Error as StdError};

use tele_drive_core::{
    Engine, MAX_COMPONENT_UTF16, NameChange, comparison_key, deduplicate_component, map_component,
};

#[test]
fn mapping_normalizes_nfc_replaces_forbidden_characters_and_escapes_reserved_names() {
    let combined = map_component("cafe\u{301}.txt", "file");
    assert_eq!(combined.mapped, "café.txt");
    assert!(combined.changes.contains(&NameChange::NfcNormalized));
    assert_eq!(comparison_key(&combined.mapped), comparison_key("CAFÉ.TXT"));

    let forbidden = map_component("a:b*c?\"d<e>f|g\\h/i\u{7}.txt", "file");
    assert_eq!(forbidden.mapped, "a_b_c__d_e_f_g_h_i_.txt");
    assert!(forbidden.changes.contains(&NameChange::ReplacedCharacters));

    let trailing = map_component("report. . ", "file");
    assert_eq!(trailing.mapped, "report");
    assert!(trailing.changes.contains(&NameChange::TrimmedTrailing));

    for empty in ["", ".", "..", "   ", "..."] {
        let mapped = map_component(empty, "file");
        assert_eq!(mapped.mapped, "file", "input {empty:?}");
        assert!(mapped.changes.contains(&NameChange::EmptyFallback));
    }

    for (original, expected) in [
        ("CON", "_CON"),
        ("con.txt", "_con.txt"),
        ("PRN .log", "_PRN .log"),
        ("COM1.bin", "_COM1.bin"),
        ("lpt9", "_lpt9"),
        ("CONSOLE.txt", "CONSOLE.txt"),
        ("COM0.txt", "COM0.txt"),
    ] {
        let mapped = map_component(original, "file");
        assert_eq!(mapped.mapped, expected, "input {original:?}");
    }
    assert!(
        map_component("NUL.txt", "file")
            .changes
            .contains(&NameChange::ReservedName)
    );
}

#[test]
fn mapping_bounds_component_length_in_utf16_and_preserves_extensions() {
    let long = format!("{}.txt", "a".repeat(300));
    let mapped = map_component(&long, "file");
    assert_eq!(mapped.mapped.encode_utf16().count(), MAX_COMPONENT_UTF16);
    assert!(mapped.mapped.ends_with(".txt"));
    assert!(mapped.changes.contains(&NameChange::LengthLimited));

    let emoji = "😀".repeat(200);
    let mapped = map_component(&emoji, "file");
    assert!(mapped.mapped.encode_utf16().count() <= MAX_COMPONENT_UTF16);
    assert_eq!(mapped.mapped.encode_utf16().count() % 2, 0);
    assert!(mapped.mapped.chars().all(|character| character == '😀'));
}

#[test]
fn collision_suffix_is_case_insensitive_and_keeps_length_bounded() {
    let mut existing = BTreeSet::new();
    existing.insert(comparison_key("café.txt"));
    existing.insert(comparison_key("café (2).txt"));
    let (candidate, suffix) = deduplicate_component("CAFÉ.txt", &existing);
    assert_eq!(candidate, "CAFÉ (3).txt");
    assert_eq!(suffix, Some(3));
    existing.insert(comparison_key(&candidate));
    let (next, suffix) = deduplicate_component("CAFÉ.txt", &existing);
    assert_eq!(next, "CAFÉ (4).txt");
    assert_eq!(suffix, Some(4));

    let free = deduplicate_component("fresh.txt", &existing);
    assert_eq!(free, ("fresh.txt".to_string(), None));

    let long = map_component(&format!("{}.bin", "x".repeat(260)), "file").mapped;
    existing.insert(comparison_key(&long));
    let (candidate, suffix) = deduplicate_component(&long, &existing);
    assert_eq!(suffix, Some(2));
    assert!(candidate.encode_utf16().count() <= MAX_COMPONENT_UTF16);
    assert!(candidate.ends_with(" (2).bin"));
}

#[test]
fn mapped_names_are_accepted_by_the_repository() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    for original in ["CON.txt", "a:b?.bin", "cafe\u{301}.txt", "trailing. "] {
        let mapped = map_component(original, "file");
        let path = format!(
            "/Imported/{}/{}",
            map_component("My:Group", "folder").mapped,
            mapped.mapped
        );
        let created = engine.create_staged_file(&path)?;
        assert_eq!(created.path, path);
    }
    Ok(())
}
