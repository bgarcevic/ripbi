//! Deployed Fabric app scripts. Read in memory, without extracting files or
//! executing code. The byte budget is shared across frontend and functions.
use super::{SkipKind, SkipNotice, is_source};
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_SCRIPT: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 8192;

pub(super) fn read(root: &Path, sources: &mut Vec<(String, String)>, skips: &mut Vec<SkipNotice>) {
    let mut remaining = MAX_TOTAL;
    for name in [
        "frontend/static-app.zip",
        "frontend/static.zip",
        "functions/functions-app.zip",
    ] {
        let path = root.join(name);
        if !path.exists() {
            continue;
        }
        let result = (|| -> Result<(), String> {
            let file = File::open(&path).map_err(|e| e.to_string())?;
            if file.metadata().map_err(|e| e.to_string())?.len() > MAX_TOTAL * 2 {
                return Err("archive exceeds compressed size limit".into());
            }
            let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
            if zip.len() > MAX_ENTRIES {
                return Err("too many archive entries".into());
            }
            let before = sources.len();
            for i in 0..zip.len() {
                let entry = zip.by_index(i).map_err(|e| e.to_string())?;
                let script = entry.name().map_err(|e| e.to_string())?;
                if !entry.is_file()
                    || !(is_source(&script) || script.ends_with(".map"))
                    || script
                        .split('/')
                        .any(|p| matches!(p, "node_modules" | "__tests__" | "__mocks__"))
                {
                    continue;
                }
                if entry.enclosed_name().is_none()
                    || script.contains(['\\', ':'])
                    || script.split('/').any(|p| matches!(p, "." | ".." | ""))
                {
                    return Err("invalid app script path".into());
                }
                let filename = format!("{name}/{}", script);
                let limit = MAX_SCRIPT.min(remaining);
                if entry.size() > limit {
                    return Err("app scripts exceed analysis size limit".into());
                }
                let mut text = String::new();
                entry
                    .take(limit + 1)
                    .read_to_string(&mut text)
                    .map_err(|e| e.to_string())?;
                remaining = remaining.saturating_sub(text.len() as u64);
                if text.len() as u64 > limit {
                    return Err("app scripts exceed analysis size limit".into());
                }
                sources.push((filename, text));
            }
            if sources.len() == before {
                return Err("no readable app scripts".into());
            }
            Ok(())
        })();
        if let Err(error) = result {
            skips.push(SkipNotice {
                path,
                location: None,
                kind: SkipKind::NotAnalyzed,
                detail: format!("incomplete Fabric app archive: {error}"),
            });
        }
    }
}
