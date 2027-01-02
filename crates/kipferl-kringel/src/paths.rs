//! Host filesystem operations available only with --allow-files.
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Component, Path, PathBuf},
};

use kringel::{CallbackError, Context, HostError, Module};

pub fn module() -> Result<Module, HostError> {
    let mut os = Module::new("os");
    os.try_function("_cwd", &[], |_: &mut Context<'_>| {
        callback(env::current_dir().and_then(text))
    })?;
    os.try_function(
        "_entries",
        &["path"],
        |_: &mut Context<'_>, path: String| callback(entries(&path)),
    )?;
    os.try_function("_kind", &["path"], |_: &mut Context<'_>, path: String| {
        callback(kind(&path))
    })?;
    os.try_function(
        "_resolve",
        &["path", "strict"],
        |_: &mut Context<'_>, path: String, strict: bool| {
            callback(resolve(Path::new(&path), strict).and_then(text))
        },
    )?;
    os.try_function(
        "_parts",
        &["parts"],
        |_: &mut Context<'_>, parts: Vec<String>| callback(components(parts)),
    )?;
    Ok(os)
}

fn callback<T>(result: io::Result<T>) -> Result<T, CallbackError> {
    result.map_err(|error| CallbackError::runtime_error(error.to_string()))
}

fn text(path: PathBuf) -> io::Result<String> {
    utf8(path.into_os_string())
}

fn utf8(value: OsString) -> io::Result<String> {
    value
        .into_string()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "expected a UTF-8 path"))
}

fn entries(path: &str) -> io::Result<Vec<String>> {
    fs::read_dir(path)?
        .map(|entry| utf8(entry?.file_name()))
        .collect()
}

fn missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

fn kind(path: &str) -> io::Result<&'static str> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_dir() => Ok("dir"),
        Ok(meta) if meta.is_file() => Ok("file"),
        Ok(_) => Ok("other"),
        Err(err) if missing(&err) => Ok(""),
        #[cfg(unix)]
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => Ok(""),
        Err(err) => Err(err),
    }
}

// Path construction removes redundant separators and dots. Keep ".." until
// resolve() because the previous component may be a symbolic link.
fn components(parts: Vec<String>) -> io::Result<(String, String, String, bool)> {
    let joined: PathBuf = parts.into_iter().collect();
    let mut path: PathBuf = joined
        .components()
        .filter(|part| *part != Component::CurDir)
        .collect();
    if path.as_os_str().is_empty() {
        path.push(".");
    }
    let absolute = path.is_absolute();
    let name = match path.components().next_back() {
        Some(Component::Normal(name)) => utf8(name.to_owned())?,
        Some(Component::ParentDir) => String::from(".."),
        _ => String::new(),
    };
    let parent = path.parent().unwrap_or(&path);
    let parent = if parent.as_os_str().is_empty() {
        String::from(".")
    } else {
        text(parent.to_owned())?
    };
    Ok((text(path)?, parent, name, absolute))
}

fn resolve(path: &Path, strict: bool) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Err(err) if !strict && missing(&err) => {}
        result => return result,
    }
    // A missing component can be followed by ".." and an existing symlink.
    // Resolve each prefix again once the path reaches an existing directory.
    let mut resolved = PathBuf::new();
    for component in env::current_dir()?.join(path).components() {
        if component == Component::ParentDir {
            resolved.pop();
        } else {
            resolved.push(component);
            match fs::canonicalize(&resolved) {
                Ok(real) => resolved = real,
                Err(err) if missing(&err) => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(resolved)
}
