use std::path::PathBuf;

/// Consume a nonempty path, leaving the index on its value. The caller's
/// flag prefix and the short help flag cannot stand in for a path.
pub(crate) fn option_value<'a>(
    args: &'a [String],
    index: &mut usize,
    flag_prefix: &str,
) -> Result<&'a str, String> {
    let flag = &args[*index];
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .filter(|&value| !value.is_empty() && value != "-h" && !value.starts_with(flag_prefix))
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
    *home = Some(PathBuf::from(option_value(args, index, "-")?));
    Ok(())
}
