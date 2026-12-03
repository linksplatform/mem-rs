use regex::Regex;
use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;

// Match the plain dependency and the commented inline-table alternatives.
pub fn with_version<'a>(readme: &'a str, version: &str) -> Option<Cow<'a, str>> {
    let dependency = Regex::new(
        r#"(?m)^([ \t]*(?:#[ \t]*)?platform-mem[ \t]*=[ \t]*(?:\{[^}\r\n]*?\bversion[ \t]*=[ \t]*)?")[^"\r\n]*(")"#,
    )
    .expect("valid dependency pattern");
    if !dependency.is_match(readme) {
        return None;
    }
    Some(dependency.replace_all(readme, format!("${{1}}{version}${{2}}").as_str()))
}

pub fn update(rust_root: &str, version: &str) -> Result<Option<String>, String> {
    let path = format!("{rust_root}/README.md");
    let readme = match fs::read_to_string(&path) {
        Ok(readme) => readme,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read {path}: {error}")),
    };
    if let Some(updated) = with_version(&readme, version) {
        if updated != readme {
            fs::write(&path, updated.as_ref())
                .map_err(|error| format!("Could not write {path}: {error}"))?;
            return Ok(Some(path));
        }
    }
    Ok(None)
}
