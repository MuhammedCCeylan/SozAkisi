use crate::state::FontEntry;
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, Interface};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontSetBuilder1,
    DWRITE_FONT_PROPERTY_ID_WIN32_FAMILY_NAME,
};

pub fn scan_font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let p = entry.path();
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                files.push(p);
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

/// Loads all .ttf/.otf/.ttc files from the watched directories directly into a DirectWrite FontCollection
/// without installing them system-wide. Supports instant hot-reload!
pub fn build_custom_font_collection(
    factory: &IDWriteFactory,
    dirs: &[PathBuf],
) -> (Option<IDWriteFontCollection>, Vec<FontEntry>) {
    let files = scan_font_files(dirs);
    if files.is_empty() {
        return (None, Vec::new());
    }

    let Ok(factory5) = factory.cast::<IDWriteFactory5>() else {
        return (None, Vec::new());
    };

    unsafe {
        let Ok(builder) = factory5.CreateFontSetBuilder() else {
            return (None, Vec::new());
        };
        let Ok(builder1) = builder.cast::<IDWriteFontSetBuilder1>() else {
            return (None, Vec::new());
        };

        let mut loaded_entries = Vec::new();
        let mut any_added = false;

        for path in &files {
            let wide = HSTRING::from(path.as_os_str());
            if let Ok(font_file) = factory.CreateFontFileReference(&wide, None) {
                if builder1.AddFontFile(&font_file).is_ok() {
                    any_added = true;
                    // Fallback friendly name derived from filename; updated below from actual DirectWrite table
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Özel Font")
                        .to_string();
                    loaded_entries.push(FontEntry {
                        family_name: stem,
                        file_path: path.clone(),
                    });
                }
            }
        }

        if !any_added {
            return (None, Vec::new());
        }

        let Ok(font_set) = builder1.CreateFontSet() else {
            return (None, Vec::new());
        };

        // Read actual Win32/DirectWrite family names so formats match CreateTextFormat
        let mut actual_entries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if let Ok(strings) = font_set.GetPropertyValues(DWRITE_FONT_PROPERTY_ID_WIN32_FAMILY_NAME) {
            let count = strings.GetCount();
            for idx in 0..count {
                if let Ok(len) = strings.GetStringLength(idx) {
                    let mut buf = vec![0u16; len as usize + 1];
                    if strings.GetString(idx, &mut buf).is_ok() {
                        let name = String::from_utf16_lossy(&buf[..len as usize]);
                        if !name.is_empty() && seen.insert(name.clone()) {
                            let matched_path = loaded_entries
                                .get(idx as usize)
                                .map(|e| e.file_path.clone())
                                .unwrap_or_else(|| files[0].clone());
                            actual_entries.push(FontEntry {
                                family_name: name,
                                file_path: matched_path,
                            });
                        }
                    }
                }
            }
        }

        let Ok(collection) = factory5.CreateFontCollectionFromFontSet(&font_set) else {
            return (None, actual_entries);
        };
        let Ok(base_coll) = collection.cast::<IDWriteFontCollection>() else {
            return (None, actual_entries);
        };

        if actual_entries.is_empty() {
            actual_entries = loaded_entries;
        }
        (Some(base_coll), actual_entries)
    }
}

pub fn copy_font_into_user_dir(src: &Path) -> Result<PathBuf, String> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
        return Err("Yalnızca .ttf, .otf veya .ttc font dosyaları desteklenir.".into());
    }
    let name = src
        .file_name()
        .ok_or_else(|| "Geçersiz dosya adı".to_string())?;
    let dest = sozakisi_core::AppSettings::user_fonts_dir().join(name);
    fs::copy(src, &dest).map_err(|e| format!("Font kopyalanamadı: {e}"))?;
    Ok(dest)
}
