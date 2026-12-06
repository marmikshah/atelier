use std::path::PathBuf;

/// Consume the argument following a path option, leaving the index on its value.
pub(crate) fn option_value<'a>(
    args: &'a [String],
    index: &mut usize,
    flag: &str,
) -> Result<&'a str, String> {
    *index += 1;
    args.get(*index)
        .filter(|value| !value.is_empty() && !value.starts_with('-'))
        .map(String::as_str)
        .ok_or_else(|| format!("{flag} needs a value"))
}

pub(crate) fn take_home(
    args: &[String],
    index: &mut usize,
    home: &mut Option<PathBuf>,
) -> Result<(), String> {
    if home.is_some() {
        return Err("--home may only be passed once".into());
    }
    *home = Some(PathBuf::from(option_value(args, index, "--home")?));
    Ok(())
}
