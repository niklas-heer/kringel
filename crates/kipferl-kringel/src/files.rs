//! Optional file handles belong to a single script invocation.
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
};

use kringel::{CallbackError, Context, HostError, Module};

pub fn register(sys: &mut Module) -> Result<(), HostError> {
    let mut files = Files::default();
    sys.try_function(
        "_file",
        &["operation", "handle", "text"],
        move |_: &mut Context<'_>, operation: String, handle: usize, text: String| {
            files
                .apply(&operation, handle, &text)
                .map_err(|error| CallbackError::runtime_error(error.to_string()))
        },
    )?;
    Ok(())
}

#[derive(Default)]
struct Files {
    handles: HashMap<usize, File>,
    last: usize,
}

impl Files {
    fn apply(&mut self, operation: &str, handle: usize, text: &str) -> io::Result<(usize, String)> {
        let closed = || io::Error::other("I/O operation on closed file");
        match operation {
            "r" | "w" => {
                let id = self
                    .last
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("too many files"))?;
                let file = if operation == "r" {
                    File::open(text)?
                } else {
                    File::create(text)?
                };
                self.handles.insert(id, file);
                self.last = id;
                Ok((id, String::new()))
            }
            "read" => {
                const LIMIT: u32 = 128 * 1024 * 1024;
                let file = self.handles.get_mut(&handle).ok_or_else(closed)?;
                let mut data = String::new();
                file.take(u64::from(LIMIT) + 1).read_to_string(&mut data)?;
                if data.len() > usize::try_from(LIMIT).map_err(io::Error::other)? {
                    return Err(io::Error::other("read exceeds 128 MiB"));
                }
                Ok((handle, data))
            }
            "write" => {
                self.handles
                    .get_mut(&handle)
                    .ok_or_else(closed)?
                    .write_all(text.as_bytes())?;
                Ok((handle, String::new()))
            }
            "close" => {
                self.handles.remove(&handle).ok_or_else(closed)?;
                Ok((handle, String::new()))
            }
            _ => Err(io::Error::other("unknown file operation")),
        }
    }
}
