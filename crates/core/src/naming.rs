//! Cross-platform name mapping for imported remote names (Q09).
//!
//! Remote names are preserved verbatim in metadata while a separate mapped
//! name is used for virtual paths and Windows drive display. Mapping applies
//! Unicode NFC normalization, replaces characters Windows forbids, trims
//! trailing spaces and dots, escapes reserved device names, bounds component
//! length in UTF-16 units, and resolves case-insensitive collisions with a
//! numeric suffix. Existing repository paths keep their legacy lowercase keys;
//! imported names are compared against NFC-folded lowercase keys.

use serde::Serialize;
use std::collections::BTreeSet;
use unicode_normalization::UnicodeNormalization;

/// Maximum UTF-16 code units in one Windows path component.
pub const MAX_COMPONENT_UTF16: usize = 255;

/// Why a mapped component differs from its original name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NameChange {
    /// Unicode canonical normalization (NFC) changed the string.
    NfcNormalized,
    /// Characters forbidden on Windows were replaced with underscores.
    ReplacedCharacters,
    /// Trailing spaces or dots were removed.
    TrimmedTrailing,
    /// An empty or dot-only name used the caller-provided fallback.
    EmptyFallback,
    /// A Windows reserved device name was escaped with a leading underscore.
    ReservedName,
    /// The component exceeded the Windows UTF-16 length limit.
    LengthLimited,
    /// A case-insensitive collision was resolved with a numeric suffix.
    CollisionSuffix,
}

/// A remote component and its Windows-safe mapped form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MappedComponent {
    /// Original remote name preserved for traceability.
    pub original: String,
    /// Windows-safe component used in the virtual path.
    pub mapped: String,
    /// Transformations applied while mapping.
    pub changes: Vec<NameChange>,
}

/// Comparison key for mapped paths: NFC normalized then Unicode lowercase.
pub fn comparison_key(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

fn reserved_device_name(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

fn truncate_utf16(value: &str, max_units: usize) -> String {
    let mut units = 0_usize;
    let mut end = 0_usize;
    for (index, character) in value.char_indices() {
        let width = character.len_utf16();
        if units + width > max_units {
            break;
        }
        units += width;
        end = index + character.len_utf8();
    }
    value[..end].to_string()
}

fn truncate_preserving_extension(value: &str, max_units: usize) -> String {
    if let Some(dot) = value.rfind('.')
        && dot > 0
    {
        let extension = &value[dot..];
        let extension_units = extension.encode_utf16().count();
        if extension_units <= 64 && extension_units < max_units {
            let base = truncate_utf16(&value[..dot], max_units - extension_units);
            let base = base.trim_end_matches([' ', '.']);
            if !base.is_empty() {
                return format!("{base}{extension}");
            }
        }
    }
    truncate_utf16(value, max_units)
}

/// Map one remote file or folder name to a Windows-safe component.
///
/// The original name is retained in the returned value. A component that is
/// empty after mapping uses `fallback` (for example `file` or `folder`).
pub fn map_component(original: &str, fallback: &str) -> MappedComponent {
    let normalized: String = original.nfc().collect();
    let mut changes = Vec::new();
    if normalized != original {
        changes.push(NameChange::NfcNormalized);
    }
    let mut replaced = false;
    let mut mapped = String::with_capacity(normalized.len());
    for character in normalized.chars() {
        let forbidden = matches!(
            character,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
        ) || character.is_control();
        if forbidden {
            mapped.push('_');
            replaced = true;
        } else {
            mapped.push(character);
        }
    }
    if replaced {
        changes.push(NameChange::ReplacedCharacters);
    }
    let trimmed = mapped.trim_end_matches([' ', '.']);
    if trimmed.len() != mapped.len() {
        changes.push(NameChange::TrimmedTrailing);
        mapped = trimmed.to_string();
    }
    if mapped.is_empty() || mapped == "." || mapped == ".." {
        changes.push(NameChange::EmptyFallback);
        mapped = fallback.to_string();
    }
    if reserved_device_name(&mapped) {
        changes.push(NameChange::ReservedName);
        mapped.insert(0, '_');
    }
    if mapped.encode_utf16().count() > MAX_COMPONENT_UTF16 {
        changes.push(NameChange::LengthLimited);
        mapped = truncate_preserving_extension(&mapped, MAX_COMPONENT_UTF16);
        let trimmed = mapped.trim_end_matches([' ', '.']).to_string();
        mapped = if trimmed.is_empty() {
            fallback.to_string()
        } else {
            trimmed
        };
    }
    MappedComponent {
        original: original.to_string(),
        mapped,
        changes,
    }
}

/// Append a numeric collision suffix before a short file extension.
///
/// The result stays within [`MAX_COMPONENT_UTF16`] UTF-16 code units.
pub fn with_collision_suffix(mapped: &str, suffix_number: u32) -> String {
    let suffix = format!(" ({suffix_number})");
    let (base, extension) = match mapped.rfind('.') {
        Some(dot) if dot > 0 && mapped[dot..].encode_utf16().count() <= 64 => {
            (&mapped[..dot], &mapped[dot..])
        }
        _ => (mapped, ""),
    };
    let reserved = suffix.encode_utf16().count() + extension.encode_utf16().count();
    let max_base = MAX_COMPONENT_UTF16.saturating_sub(reserved).max(1);
    let mut base = truncate_utf16(base, max_base);
    base = base.trim_end_matches([' ', '.']).to_string();
    if base.is_empty() {
        base.push_str("file");
    }
    format!("{base}{suffix}{extension}")
}

/// Resolve a case-insensitive collision by appending ` (2)`, ` (3)`, and so on.
///
/// `existing` contains [`comparison_key`] values. The returned suffix number
/// is `None` when `mapped` itself is free.
pub fn deduplicate_component(mapped: &str, existing: &BTreeSet<String>) -> (String, Option<u32>) {
    let mut candidate = mapped.to_string();
    let mut suffix = 2_u32;
    while existing.contains(&comparison_key(&candidate)) {
        candidate = with_collision_suffix(mapped, suffix);
        suffix += 1;
    }
    let used = if candidate == mapped {
        None
    } else {
        Some(suffix - 1)
    };
    (candidate, used)
}
