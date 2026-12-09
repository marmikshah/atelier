//! Filesystem roots for HTTP tool arguments.

use atelier_studio::ToolName;
use rmcp::ErrorData;
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub(super) struct HttpPathRoots {
    import: Option<std::path::PathBuf>,
    export: Option<std::path::PathBuf>,
}

impl HttpPathRoots {
    pub(super) fn new(
        import: Option<std::path::PathBuf>,
        export: Option<std::path::PathBuf>,
    ) -> Self {
        Self { import, export }
    }

    /// Resolve only the parameters that can touch files outside the document
    /// store. HTTP callers submit relative paths; CLI, replay, and stdio never
    /// enter this policy and retain their native filesystem behavior.
    pub(super) fn rewrite(&self, tool: ToolName, args: &mut Value) -> Result<(), ErrorData> {
        match tool {
            ToolName::DocRef => rewrite_http_path(
                args,
                "path",
                self.import.as_deref(),
                "ATELIER_IMPORT_ROOT",
                true,
            ),
            ToolName::DocLook | ToolName::DocFrameDiff | ToolName::DocSeamReport => {
                rewrite_http_path(
                    args,
                    "out_path",
                    self.export.as_deref(),
                    "ATELIER_EXPORT_ROOT",
                    false,
                )
            }
            ToolName::DocExport => {
                rewrite_http_path(
                    args,
                    "out_path",
                    self.export.as_deref(),
                    "ATELIER_EXPORT_ROOT",
                    false,
                )?;
                if args.get("op").and_then(Value::as_str) == Some("sheet")
                    && let Some(out) = args.get("out_path").and_then(Value::as_str)
                    && let Some(root) = self.export.as_deref()
                {
                    let ext = if args.get("meta").and_then(Value::as_str) == Some("godot") {
                        "tres"
                    } else {
                        "json"
                    };
                    let sidecar = std::path::Path::new(out).with_extension(ext);
                    let resolved_sidecar = canonical_output_path(&sidecar)
                        .map_err(|e| ErrorData::invalid_params(e, None))?;
                    if resolved_sidecar == root || !resolved_sidecar.starts_with(root) {
                        return Err(ErrorData::invalid_params(
                            "HTTP sheet sidecar path escapes configured ATELIER_EXPORT_ROOT",
                            None,
                        ));
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

fn rewrite_http_path(
    args: &mut Value,
    field: &str,
    root: Option<&std::path::Path>,
    root_env: &str,
    must_exist: bool,
) -> Result<(), ErrorData> {
    let Some(slot) = args.get_mut(field) else {
        return Ok(());
    };
    if slot.is_null() {
        return Ok(());
    }
    let raw = slot.as_str().ok_or_else(|| {
        ErrorData::invalid_params(
            format!("HTTP `{field}` must be a relative path string"),
            None,
        )
    })?;
    let resolved = resolve_http_path(root, raw, root_env, must_exist)
        .map_err(|error| ErrorData::invalid_params(error, None))?;
    *slot = Value::String(resolved.to_string_lossy().into_owned());
    Ok(())
}

fn resolve_http_path(
    root: Option<&std::path::Path>,
    raw: &str,
    root_env: &str,
    must_exist: bool,
) -> Result<std::path::PathBuf, String> {
    use std::path::Component;

    let Some(root) = root else {
        return Err(format!(
            "external file paths are disabled over HTTP; configure {root_env} and pass a relative path"
        ));
    };
    let relative = std::path::Path::new(raw);
    if raw.is_empty() || relative.is_absolute() {
        return Err(format!(
            "HTTP file path must be non-empty and relative, got `{raw}`"
        ));
    }
    let mut joined = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => joined.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "HTTP file path cannot be absolute or contain parent traversal, got `{raw}`"
                ));
            }
        }
    }
    let resolved = if must_exist {
        std::fs::canonicalize(&joined)
            .map_err(|error| format!("cannot access HTTP input `{raw}`: {error}"))?
    } else {
        canonical_output_path(&joined)?
    };
    if !resolved.starts_with(root) {
        return Err(format!("HTTP file path escapes configured {root_env}"));
    }
    if resolved == root {
        return Err(format!(
            "HTTP file path must name a file inside {root_env}, got `{raw}`"
        ));
    }
    if !must_exist
        && let Ok(meta) = std::fs::symlink_metadata(&resolved)
        && meta.file_type().is_dir()
    {
        return Err(format!(
            "HTTP output path `{raw}` points to an existing directory"
        ));
    }
    Ok(resolved)
}

/// Resolve the nearest existing output ancestor, then append the missing
/// suffix to its canonical path. Returning this path (rather than the original
/// lexical path) prevents an already-present symlink from being followed a
/// second time after validation.
fn canonical_output_path(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let mut current = path;
    let mut suffix = Vec::new();
    loop {
        match std::fs::symlink_metadata(current) {
            Ok(_) => {
                let mut resolved = std::fs::canonicalize(current).map_err(|error| {
                    format!("cannot resolve HTTP output `{}`: {error}", path.display())
                })?;
                for component in suffix.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let name = current
                    .file_name()
                    .ok_or_else(|| format!("HTTP output `{}` has no file name", path.display()))?;
                suffix.push(name.to_os_string());
                current = current.parent().ok_or_else(|| {
                    format!("HTTP output `{}` has no existing ancestor", path.display())
                })?;
            }
            Err(error) => {
                return Err(format!(
                    "cannot inspect HTTP output `{}`: {error}",
                    path.display()
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dot_and_directory_output_paths_cannot_escape_export_root_to_parent() {
        let temp = std::env::temp_dir().join(format!("atelier-http-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join("subdir")).unwrap();
        let root = std::fs::canonicalize(&temp).unwrap();
        let roots = HttpPathRoots::new(None, Some(root.clone()));

        for bad in [".", "./.", "subdir", "subdir/."] {
            let mut args = json!({"op": "sheet", "out_path": bad});
            assert!(
                roots.rewrite(ToolName::DocExport, &mut args).is_err(),
                "accepted directory output path {bad:?}: {args}"
            );
        }

        let mut good = json!({"op": "sheet", "out_path": "subdir/hero.png"});
        roots.rewrite(ToolName::DocExport, &mut good).unwrap();
        assert_eq!(
            good["out_path"].as_str().unwrap(),
            root.join("subdir").join("hero.png").to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(&temp);
    }
}
