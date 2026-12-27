//! A version commit must preserve the source and resolved dependencies CI tested.
use super::exec;
use std::path::Path;

fn verify_lock(before: &str, after: &str, name: &str, old: &str, new: &str) -> Result<(), String> {
    let mut expected: toml::Value = toml::from_str(before).map_err(|e| e.to_string())?;
    let actual: toml::Value = toml::from_str(after).map_err(|e| e.to_string())?;
    for package in expected["package"].as_array_mut().ok_or("Invalid Cargo.lock")? {
        if package["name"].as_str() == Some(name)
            && package["version"].as_str() == Some(old)
            && package.get("source").is_none()
        {
            package["version"] = new.into();
        }
        // The example locks both the compatibility shim and the library.
        if let Some(deps) = package.get_mut("dependencies").and_then(|d| d.as_array_mut()) {
            for dep in deps {
                if dep.as_str() == Some(&format!("{name} {old}")) {
                    *dep = format!("{name} {new}").into();
                }
            }
        }
    }
    if actual != expected {
        return Err("Release changed locked dependencies".into());
    }
    Ok(())
}

pub fn verify(base: &str, root: &str, new: &str) -> Result<(), String> {
    let prefix = exec("git", &["-C", root, "rev-parse", "--show-prefix"])?;
    let manifest = format!("{prefix}Cargo.toml");
    let read = |rev: &str, path: &str| exec("git", &["show", &format!("{rev}:{path}")]);
    let mut expected: toml::Value =
        toml::from_str(&read(base, &manifest)?).map_err(|e| e.to_string())?;
    let actual: toml::Value =
        toml::from_str(&read("HEAD", &manifest)?).map_err(|e| e.to_string())?;
    let name = expected["package"]["name"].as_str().ok_or("Missing name")?.to_owned();
    let old = expected["package"]["version"].as_str().ok_or("Missing version")?.to_owned();
    expected["package"]["version"] = new.into();
    if actual != expected {
        return Err("Only the package version may change in Cargo.toml".into());
    }
    let diff = exec("git", &["diff", "--raw", "-z", "--no-renames", base, "HEAD"])?;
    let mut records = diff.split_terminator('\0');
    while let Some(metadata) = records.next() {
        let path = records.next().ok_or("Missing path")?;
        let file = path.strip_prefix(&prefix).ok_or("Change outside release root")?;
        match file {
            "CHANGELOG.md" if metadata.starts_with(":000000 100644 ") => continue,
            _ if metadata.starts_with(":100644 000000 ")
                && Path::new(file).parent() == Some(Path::new("changelog.d"))
                && file.ends_with(".md")
                && file != "changelog.d/README.md" =>
            {
                continue;
            }
            _ if !metadata.starts_with(":100644 100644 ") => {
                return Err(format!("Unexpected release file mode for {path:?}"));
            }
            "README.md" | "CHANGELOG.md" | "Cargo.toml" => (),
            "Cargo.lock" | "examples/doublets_persistence/Cargo.lock" => {
                verify_lock(&read(base, path)?, &read("HEAD", path)?, &name, &old, new)?;
            }
            _ => return Err(format!("Untested release change to {path:?}")),
        }
    }
    Ok(())
}

#[test]
fn only_local_versions_and_references_may_change() {
    let lock = "[[package]]\nname='lib'\nversion='1'\n[[package]]\nname='app'\nversion='2'\ndependencies=['lib 1']";
    let updated = lock.replace('1', "3");
    assert!(verify_lock(lock, &updated, "lib", "1", "3").is_ok());
    assert!(verify_lock(lock, &updated.replace('2', "4"), "lib", "1", "3").is_err());
}
