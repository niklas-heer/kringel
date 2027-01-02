//! Python exception instances. Native errors use the same storage, without
//! calling a Python constructor while another error is in flight.

use super::{PropertySpec, TypeSpec, list, proxy, str, tuple};
use crate::error::{ErrorKind, Raised};
use crate::heap::{Bytes, ExceptionObject, Traceback, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::value::Value;
use crate::vm::Vm;

macro_rules! field {
    ($name:literal, $field:ident) => {
        PropertySpec::new(
            $name,
            |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.$field),
            Some(|vm, args| {
                vm.object_mut::<ExceptionObject>(args.receiver(vm))?.$field = args.required(vm, 1);
                Ok(Value::NONE)
            }),
        )
    };
}

const BASE: &[PropertySpec] = &[
    PropertySpec::new("__dict__", proxy::view, Some(proxy::replace)),
    PropertySpec::new(
        "args",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.args),
        Some(|vm, args| {
            let items = tuple::from_iterable(vm, args.required(vm, 1), TypeId::TUPLE)?;
            vm.object_mut::<ExceptionObject>(args.receiver(vm))?.args = items;
            Ok(Value::NONE)
        }),
    ),
    PropertySpec::new(
        "__cause__",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.cause),
        Some(|vm, args| set_link(vm, args, true)),
    ),
    PropertySpec::new(
        "__context__",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.context),
        Some(|vm, args| set_link(vm, args, false)),
    ),
    PropertySpec::new(
        "__traceback__",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.traceback),
        Some(set_traceback),
    ),
    PropertySpec::new(
        "__suppress_context__",
        |vm, args| {
            Ok(Value::bool(
                vm.object::<ExceptionObject>(args.receiver(vm))?
                    .suppress_context,
            ))
        },
        Some(|vm, args| {
            let value = args.required(vm, 1);
            if vm.type_of(value) != TypeId::BOOL {
                return Err(Raised::type_error("attribute value type must be bool"));
            }
            vm.object_mut::<ExceptionObject>(args.receiver(vm))?
                .suppress_context = value == Value::TRUE;
            Ok(Value::NONE)
        }),
    ),
];

const UNICODE: &[PropertySpec] = &[
    field!("encoding", encoding),
    field!("object", obj),
    field!("reason", reason),
    PropertySpec::new(
        "start",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.start),
        Some(|vm, args| {
            let value = position(vm, args)?;
            vm.object_mut::<ExceptionObject>(args.receiver(vm))?.start = value;
            Ok(Value::NONE)
        }),
    ),
    PropertySpec::new(
        "end",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.end),
        Some(|vm, args| {
            let value = position(vm, args)?;
            vm.object_mut::<ExceptionObject>(args.receiver(vm))?.end = value;
            Ok(Value::NONE)
        }),
    ),
];
const OS: &[PropertySpec] = &[
    field!("errno", errno),
    #[cfg(windows)]
    PropertySpec::new(
        "winerror",
        |vm, args| Ok(vm.object::<ExceptionObject>(args.receiver(vm))?.value),
        Some(|vm, args| {
            let value = args.required(vm, 1);
            let exc = vm.object_mut::<ExceptionObject>(args.receiver(vm))?;
            exc.value = value;
            exc.has_winerror = true;
            Ok(Value::NONE)
        }),
    ),
    field!("strerror", strerror),
    field!("filename", filename),
    field!("filename2", filename2),
    PropertySpec::new(
        "characters_written",
        |vm, args| {
            let count = vm
                .object::<ExceptionObject>(args.receiver(vm))?
                .characters_written;
            if count == Value::UNSET {
                return Err(Raised::attribute_error("characters_written"));
            }
            Ok(count)
        },
        Some(|vm, args| {
            let count = vm.index_or(args.required(vm, 1), ErrorKind::OverflowError)?;
            let value = if count == -1 {
                Value::UNSET
            } else {
                vm.try_int(count)?
            };
            vm.object_mut::<ExceptionObject>(args.receiver(vm))?
                .characters_written = value;
            Ok(Value::NONE)
        }),
    ),
];
// A SyntaxError cannot also be an OSError, ImportError or Unicode codec
// error (see solid). Reuse their traced slots without growing every exception.
// Keep the descriptor names and the order in SyntaxError.args[1] together.
macro_rules! syntax_fields {
    ($($name:literal => $slot:ident,)+) => {
        const SYNTAX: &[PropertySpec] = &[
            field!("msg", value),
            $(field!($name, $slot),)+
            field!("print_file_and_line", encoding),
        ];

        impl ExceptionObject {
            const fn set_location(&mut self, fields: [Value; 6]) {
                [$(self.$slot,)+] = fields;
            }

            const fn location(&self) -> [Value; 6] {
                [$(self.$slot,)+]
            }
        }
    };
}

syntax_fields! {
    "filename" => filename,
    "lineno" => errno,
    "offset" => path,
    "text" => reason,
    "end_lineno" => filename2,
    "end_offset" => name_from,
}

const IMPORT: &[PropertySpec] = &[
    field!("name", name),
    field!("path", path),
    field!("name_from", name_from),
    field!("msg", value),
];
const ATTR: &[PropertySpec] = &[field!("name", name), field!("obj", obj)];
const NAME: &[PropertySpec] = &[field!("name", name)];
const STOP: &[PropertySpec] = &[field!("value", value)];
const EXIT: &[PropertySpec] = &[field!("code", value)];

const INIT: Parameters = Parameters::SELF.rest();
const BASE_METHODS: &[&NativeSpec] = &[
    &NativeSpec::new("__init__", INIT, init),
    &NativeSpec::new("__repr__", Parameters::SELF, |vm, args| {
        repr(vm, args.receiver(vm))
    }),
    &NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
        display(vm, args.receiver(vm))
    }),
    &NativeSpec::new(
        "with_traceback",
        Parameters::positional(&["self", "tb"]),
        |vm, args| {
            set_traceback(vm, args)?;
            Ok(args.receiver(vm))
        },
    ),
    &NativeSpec::new(
        "add_note",
        Parameters::positional(&["self", "note"]),
        add_note,
    ),
];
const NAME_INIT: &[&NativeSpec] = &[&NativeSpec::new(
    "__init__",
    INIT.keyword_only(&["name"]),
    init,
)];
const ATTR_INIT: &[&NativeSpec] = &[&NativeSpec::new(
    "__init__",
    INIT.keyword_only(&["name", "obj"]),
    init,
)];
const IMPORT_INIT: &[&NativeSpec] = &[&NativeSpec::new(
    "__init__",
    INIT.keyword_only(&["name", "path", "name_from"]),
    init,
)];

pub const fn spec(id: TypeId, base: TypeId) -> TypeSpec {
    TypeSpec {
        base: Some(base),
        can_be_base: true,
        new: Some(NativeSpec::new(
            "__new__",
            Parameters::positional(&["cls"]).rest().extra_keywords(),
            new,
        )),
        methods: match id {
            TypeId::BASE_EXCEPTION => BASE_METHODS,
            TypeId::NAME_ERROR => NAME_INIT,
            TypeId::ATTRIBUTE_ERROR => ATTR_INIT,
            TypeId::IMPORT_ERROR => IMPORT_INIT,
            _ => &[],
        },
        properties: match id {
            TypeId::BASE_EXCEPTION => BASE,
            TypeId::NAME_ERROR => NAME,
            TypeId::ATTRIBUTE_ERROR => ATTR,
            TypeId::STOP_ITERATION => STOP,
            TypeId::SYSTEM_EXIT => EXIT,
            TypeId::IMPORT_ERROR => IMPORT,
            TypeId::SYNTAX_ERROR => SYNTAX,
            TypeId::UNICODE_DECODE_ERROR | TypeId::UNICODE_ENCODE_ERROR => UNICODE,
            TypeId::OS_ERROR => OS,
            _ => &[],
        },
        missing: match id {
            TypeId::BASE_EXCEPTION => "__setstate__",
            _ => "",
        },
        ..TypeSpec::built_in(id)
    }
}

/// Only classes that add fields impose a new layout constraint on multiple
/// inheritance. For example, `TypeError` and `ValueError` can share the same base.
pub fn solid(id: TypeId, mro: &[TypeId]) -> TypeId {
    if ErrorKind::from_type(id).is_none() {
        return id;
    }
    mro.iter()
        .copied()
        .find(|&base| {
            matches!(
                base,
                TypeId::BASE_EXCEPTION
                    | TypeId::STOP_ITERATION
                    | TypeId::SYSTEM_EXIT
                    | TypeId::NAME_ERROR
                    | TypeId::ATTRIBUTE_ERROR
                    | TypeId::IMPORT_ERROR
                    | TypeId::SYNTAX_ERROR
                    | TypeId::OS_ERROR
                    | TypeId::UNICODE_DECODE_ERROR
                    | TypeId::UNICODE_ENCODE_ERROR
            )
        })
        .unwrap_or(id)
}

fn position(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 1);
    if vm.as_int(value).is_none() {
        return Err(Raised::type_error("an integer is required"));
    }
    let index = vm.index_or(value, ErrorKind::OverflowError)?;
    vm.try_int(index)
}

/// For object-valued members, deleting the attribute resets the field to None.
pub fn deletion(vm: &mut Vm, object: Value, name: &str) -> Result<Option<Value>, Raised> {
    match name {
        "__dict__" => Err(Raised::type_error("cannot delete __dict__")),
        "__suppress_context__" | "start" | "end" => {
            Err(Raised::type_error("can't delete numeric/char attribute"))
        }
        "args" | "__context__" | "__cause__" | "__traceback__" => {
            Err(Raised::type_error(format!("{name} may not be deleted")))
        }
        "characters_written" => {
            vm.object_mut::<ExceptionObject>(object)?.characters_written = Value::UNSET;
            Ok(None)
        }
        #[cfg(windows)]
        "winerror" => {
            let exc = vm.object_mut::<ExceptionObject>(object)?;
            exc.value = Value::NONE;
            exc.has_winerror = false;
            Ok(None)
        }
        _ => Ok(Some(Value::NONE)),
    }
}

fn set_link(vm: &mut Vm, args: Args, cause: bool) -> Result<Value, Raised> {
    let value = args.required(vm, 1);
    if value != Value::NONE && vm.heap.get::<ExceptionObject>(value).is_none() {
        let link = if cause { "cause" } else { "context" };
        return Err(Raised::type_error(format!(
            "exception {link} must be None or derive from BaseException"
        )));
    }
    let exc = vm.object_mut::<ExceptionObject>(args.receiver(vm))?;
    if cause {
        exc.cause = value;
        exc.suppress_context = true;
    } else {
        exc.context = value;
    }
    Ok(Value::NONE)
}

fn set_traceback(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 1);
    if value != Value::NONE && vm.heap.get::<Traceback>(value).is_none() {
        return Err(Raised::type_error(
            "__traceback__ must be a traceback or None",
        ));
    }
    vm.object_mut::<ExceptionObject>(args.receiver(vm))?
        .traceback = value;
    Ok(Value::NONE)
}

fn add_note(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let note = args.required(vm, 1);
    if vm.heap.str(note).is_none() {
        return Err(Raised::type_error(format!(
            "note must be a str, not '{}'",
            vm.type_name(note)
        )));
    }
    let object = args.receiver(vm);
    let name = vm.intern("__notes__")?;
    if let Some(notes) = vm.find_attr(object, name)? {
        if vm.layout_of(notes) != TypeId::LIST {
            return Err(Raised::type_error(
                "Cannot add note: __notes__ is not a list",
            ));
        }
        list::append(vm, notes, note)?;
    } else {
        let notes = list::try_new(vm, vec![note])?;
        vm.set_attr(object, name, notes)?;
    }
    Ok(Value::NONE)
}

impl ExceptionObject {
    /// Only the innermost failed lookup supplies the name and receiver.
    pub fn fill_lookup_details(&mut self, object: Value, name: Value) {
        if !self.has_lookup_details && self.name == Value::NONE && self.obj == Value::NONE {
            self.name = name;
            self.obj = object;
            self.has_lookup_details = true;
        }
    }

    pub const fn new(args: Value) -> Self {
        Self {
            args,
            cause: Value::NONE,
            context: Value::NONE,
            traceback: Value::NONE,
            suppress_context: false,
            has_winerror: false,
            has_lookup_details: false,
            value: Value::NONE,
            name: Value::NONE,
            obj: Value::NONE,
            path: Value::NONE,
            name_from: Value::NONE,
            encoding: Value::NONE,
            start: Value::from_i32(0),
            end: Value::from_i32(0),
            reason: Value::NONE,
            errno: Value::NONE,
            strerror: Value::NONE,
            filename: Value::NONE,
            filename2: Value::NONE,
            characters_written: Value::UNSET,
        }
    }
}

fn arguments(vm: &Vm, args: Args) -> Result<Value, Raised> {
    if args.rest_len() <= 1 {
        return vm.heap.alloc_tuple(args.rest(vm, 0).as_slice());
    }
    let values: Vec<_> = (0..args.rest_len())
        .filter_map(|i| args.rest(vm, i))
        .collect();
    vm.heap.alloc_tuple(&values)
}

fn new(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let mut class = args.class(vm, TypeId::BASE_EXCEPTION)?;
    if class == TypeId::OS_ERROR
        && (2..=5).contains(&args.rest_len())
        && let Some(number) = args.rest(vm, 0)
        && let Some(super::int::IntRef::Small(errno)) = super::int::IntRef::read(&vm.heap, number)
        && is_broken_pipe(errno)
    {
        class = TypeId::BROKEN_PIPE_ERROR;
    }
    vm.try_alloc_as(ExceptionObject::new(arguments(vm, args)?), class)
}

fn is_broken_pipe(errno: i64) -> bool {
    #[cfg(unix)]
    if errno == i64::from(libc::ESHUTDOWN) {
        return true;
    }
    errno == i64::from(libc::EPIPE)
}

fn init(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let object = args.receiver(vm);
    let id = vm.type_of(object);
    // __new__ installs args even when a Python __init__ never calls super.
    // Reuse that tuple on an ordinary construction.
    let old = vm.object::<ExceptionObject>(object)?.args;
    let count = args.rest_len();
    let same = tuple::items(vm, old)
        .iter()
        .copied()
        .eq((0..count).filter_map(|i| args.rest(vm, i)));
    let items = if same { old } else { arguments(vm, args)? };
    let first = args.rest(vm, 0).unwrap_or(Value::NONE);
    vm.object_mut::<ExceptionObject>(object)?.args = items;
    if vm.is_subclass(id, TypeId::STOP_ITERATION) {
        vm.object_mut::<ExceptionObject>(object)?.value = first;
    } else if vm.is_subclass(id, TypeId::SYSTEM_EXIT) {
        vm.object_mut::<ExceptionObject>(object)?.value = if count > 1 { items } else { first };
    } else if vm.is_subclass(id, TypeId::UNICODE_DECODE_ERROR)
        || vm.is_subclass(id, TypeId::UNICODE_ENCODE_ERROR)
    {
        init_unicode(vm, object, items)?;
    } else if vm.is_subclass(id, TypeId::SYNTAX_ERROR) {
        if count > 0 {
            vm.object_mut::<ExceptionObject>(object)?.value = first;
        }
        if let &[_, details] = tuple::items(vm, items) {
            init_syntax(vm, object, details)?;
        }
    } else if vm.is_subclass(id, TypeId::OS_ERROR) && (2..=5).contains(&count) {
        let filename = args.rest(vm, 2).unwrap_or(Value::NONE);
        let second = args.rest(vm, 1).unwrap_or(Value::NONE);
        let filename2 = args.rest(vm, 4).unwrap_or(Value::NONE);
        #[cfg(windows)]
        let winerror = args.rest(vm, 3);
        let pair = if filename == Value::NONE {
            items
        } else {
            vm.heap.alloc_tuple(&[first, second])?
        };
        let exc = vm.object_mut::<ExceptionObject>(object)?;
        exc.args = pair;
        exc.errno = first;
        exc.strerror = second;
        exc.filename = filename;
        exc.filename2 = filename2;
        #[cfg(windows)]
        {
            exc.has_winerror = winerror.is_some();
            exc.value = winerror.unwrap_or(Value::NONE);
        }
    } else {
        let name = args.get(vm, 1).unwrap_or(Value::NONE);
        let extra = args.get(vm, 2).unwrap_or(Value::NONE);
        let name_from = args.get(vm, 3).unwrap_or(Value::NONE);
        let import = vm.is_subclass(id, TypeId::IMPORT_ERROR);
        let supplied = args.get(vm, 1).is_some() || args.get(vm, 2).is_some();
        let exc = vm.object_mut::<ExceptionObject>(object)?;
        exc.name = name;
        if import {
            exc.path = extra;
            exc.name_from = name_from;
            if count == 1 {
                exc.value = first;
            }
        } else {
            exc.obj = extra;
            exc.has_lookup_details = supplied;
        }
    }
    Ok(Value::NONE)
}

fn init_syntax(vm: &mut Vm, object: Value, details: Value) -> Result<(), Raised> {
    let details = tuple::from_iterable(vm, details, TypeId::TUPLE)?;
    let items = tuple::items(vm, details);
    let fields = match *items {
        [file, line, offset, text] => [file, line, offset, text, Value::NONE, Value::NONE],
        [file, line, offset, text, end_line, end_offset] => {
            [file, line, offset, text, end_line, end_offset]
        }
        [_, _, _, _, _] => {
            return Err(Raised::type_error(
                "end_offset must be provided when end_lineno is provided",
            ));
        }
        _ => {
            let count = items.len();
            let limit = if count < 4 { "least 4" } else { "most 6" };
            return Err(Raised::type_error(format!(
                "function takes at {limit} arguments ({count} given)"
            )));
        }
    };
    vm.object_mut::<ExceptionObject>(object)?
        .set_location(fields);
    Ok(())
}

fn init_unicode(vm: &mut Vm, object: Value, items: Value) -> Result<(), Raised> {
    let args = tuple::items(vm, items);
    let &[encoding, input, start, end, reason] = args else {
        return Err(Raised::type_error(format!(
            "function takes exactly 5 arguments ({} given)",
            args.len()
        )));
    };
    let decode = vm.is_subclass(vm.type_of(object), TypeId::UNICODE_DECODE_ERROR);
    for (index, value) in [(1, encoding), (2, input), (5, reason)] {
        let given = vm.type_name(value);
        if index == 2 && decode {
            if vm.heap.get::<Bytes>(value).is_none() {
                return Err(Raised::type_error(format!(
                    "a bytes-like object is required, not '{given}'"
                )));
            }
        } else if vm.heap.str(value).is_none() {
            return Err(Raised::type_error(format!(
                "argument {index} must be str, not {given}"
            )));
        }
    }
    let start = vm.index_or(start, ErrorKind::OverflowError)?;
    let end = vm.index_or(end, ErrorKind::OverflowError)?;
    let (start, end) = (vm.try_int(start)?, vm.try_int(end)?);
    let exc = vm.object_mut::<ExceptionObject>(object)?;
    exc.encoding = encoding;
    exc.obj = input;
    exc.start = start;
    exc.end = end;
    exc.reason = reason;
    Ok(())
}

pub fn repr(vm: &mut Vm, object: Value) -> Result<Value, Raised> {
    let args = vm.object::<ExceptionObject>(object)?.args;
    let items = tuple::items(vm, args);
    let text = if let &[single] = items {
        let value = vm.repr(single)?;
        format!("({})", str::read(vm, value)?.as_str())
    } else {
        let value = vm.repr(args)?;
        str::read(vm, value)?.as_str().to_owned()
    };
    vm.heap
        .alloc_str(&format!("{}{text}", vm.type_name(object)))
}

pub fn display(vm: &mut Vm, object: Value) -> Result<Value, Raised> {
    let id = vm.type_of(object);
    let exc = vm.object::<ExceptionObject>(object)?;
    if vm.is_subclass(id, TypeId::UNICODE_DECODE_ERROR)
        || vm.is_subclass(id, TypeId::UNICODE_ENCODE_ERROR)
    {
        return unicode_message(vm, object);
    }
    if vm.is_subclass(id, TypeId::SYNTAX_ERROR) {
        return syntax_message(vm, object, exc.value);
    }
    if vm.is_subclass(id, TypeId::OS_ERROR)
        && (exc.has_winerror || exc.errno != Value::NONE || exc.strerror != Value::NONE)
    {
        return os_message(vm, object);
    }
    if vm.is_subclass(id, TypeId::IMPORT_ERROR) && vm.heap.str(exc.value).is_some() {
        return Ok(exc.value);
    }
    let args = exc.args;
    match tuple::items(vm, args) {
        [] => vm.heap.alloc_str(""),
        &[key] if vm.is_subclass(id, TypeId::KEY_ERROR) => vm.repr(key),
        &[value] => vm.str(value),
        _ => vm.str(args),
    }
}

fn syntax_message(vm: &mut Vm, object: Value, message: Value) -> Result<Value, Raised> {
    let message = vm.str(message)?;
    // Formatting the message can run Python and change the location.
    let [filename, lineno, ..] = vm.object::<ExceptionObject>(object)?.location();
    let file = vm.heap.str(filename).map(|name| {
        let path = name.as_str();
        // CPython strips only the native separator, even on Windows.
        path.rsplit(std::path::MAIN_SEPARATOR)
            .next()
            .unwrap_or(path)
    });
    let line = (vm.type_of(lineno) == TypeId::INT).then(|| match vm.as_int(lineno) {
        Some(super::int::IntRef::Small(line)) => line,
        _ => -1,
    });
    let msg = str::read(vm, message)?.as_str();
    let result = match (file, line) {
        (Some(file), Some(line)) => format!("{msg} ({file}, line {line})"),
        (None, Some(line)) => format!("{msg} (line {line})"),
        (Some(file), None) => format!("{msg} ({file})"),
        (None, None) => return Ok(message),
    };
    vm.heap.alloc_str(&result)
}

fn os_message(vm: &mut Vm, object: Value) -> Result<Value, Raised> {
    let exc = vm.object::<ExceptionObject>(object)?;
    let (label, number) = if exc.has_winerror {
        ("WinError", exc.value)
    } else {
        ("Errno", exc.errno)
    };
    let (description, file, other) = (exc.strerror, exc.filename, exc.filename2);
    let number = vm.str(number)?;
    let description = vm.str(description)?;
    let mut result = format!(
        "[{label} {}] {}",
        str::read(vm, number)?.as_str(),
        str::read(vm, description)?.as_str()
    );
    for (prefix, name) in [(": ", file), (" -> ", other)] {
        if name != Value::NONE {
            let text = vm.repr(name)?;
            result.push_str(prefix);
            result.push_str(str::read(vm, text)?.as_str());
        }
    }
    vm.heap.alloc_str(&result)
}

fn unicode_message(vm: &mut Vm, object: Value) -> Result<Value, Raised> {
    let exc = vm.object::<ExceptionObject>(object)?;
    if exc.obj == Value::NONE {
        return vm.heap.alloc_str("");
    }
    let start = exc.start.as_small_int().unwrap_or(0);
    let end = exc.end.as_small_int().unwrap_or(0);
    let decode = vm.is_subclass(vm.type_of(object), TypeId::UNICODE_DECODE_ERROR);
    let (action, unit) = if decode {
        ("decode", "byte")
    } else {
        ("encode", "character")
    };
    let index = usize::try_from(start).ok();
    let single = if end != start.saturating_add(1) {
        None
    } else if decode {
        vm.heap
            .get::<Bytes>(exc.obj)
            .and_then(|b| b.data.get(index?))
            .map(|byte| format!("{byte:#04x}"))
    } else {
        vm.heap
            .str(exc.obj)
            .and_then(|s| s.as_str().chars().nth(index?))
            .map(|ch| {
                let mut text = String::new();
                str::write_number(&mut text, ch);
                format!("'{text}'")
            })
    };
    let what = single.map_or_else(
        || format!("{unit}s in position {start}-{}", end.saturating_sub(1)),
        |text| format!("{unit} {text} in position {start}"),
    );
    let (encoding, reason) = (exc.encoding, exc.reason);
    let encoding = vm.str(encoding)?;
    let reason = vm.str(reason)?;
    vm.heap.alloc_str(&format!(
        "'{}' codec can't {action} {what}: {}",
        str::read(vm, encoding)?.as_str(),
        str::read(vm, reason)?.as_str()
    ))
}

pub static TRACEBACK: TypeSpec = TypeSpec {
    properties: &[
        PropertySpec::member("tb_lineno", |vm, args| {
            let tb = vm.object::<Traceback>(args.receiver(vm))?;
            vm.try_int(vm.interpreter.trace_line(tb))
        }),
        PropertySpec::member("tb_lasti", |vm, args| {
            vm.try_int(vm.object::<Traceback>(args.receiver(vm))?.instruction)
        }),
        PropertySpec::member("tb_next", |vm, args| {
            Ok(vm.object::<Traceback>(args.receiver(vm))?.next)
        }),
    ],
    missing: "tb_frame",
    ..TypeSpec::built_in(TypeId::TRACEBACK)
};

impl Vm {
    /// Build a rooted exception without calling a Python constructor while an
    /// earlier exception may still be active.
    #[cold]
    pub(crate) fn compilation_error(
        &self,
        error: kringel_bytecode::CompileError,
        source: &str,
    ) -> Raised {
        use kringel_bytecode::CompileErrorKind;

        let kind = match error.kind {
            CompileErrorKind::Syntax => ErrorKind::SyntaxError,
            CompileErrorKind::Indentation => ErrorKind::IndentationError,
            CompileErrorKind::Tab => ErrorKind::TabError,
            CompileErrorKind::Unsupported => {
                return Raised::new(ErrorKind::NotImplementedError, error.message);
            }
        };
        let Some(location) = error.location else {
            // CPython rejects null bytes before parsing, without a location.
            let message = if source.contains('\0') {
                "source code string cannot contain null bytes".to_owned()
            } else {
                error.message
            };
            return Raised::new(kind, message);
        };
        let message = location.message.as_deref().unwrap_or(&error.message);
        self.syntax_exception(kind, message, &error.file, &location)
            .unwrap_or_else(std::convert::identity)
    }

    fn syntax_exception(
        &self,
        kind: ErrorKind,
        message: &str,
        filename: &str,
        location: &kringel_bytecode::SyntaxLocation,
    ) -> Result<Raised, Raised> {
        let message = self.heap.alloc_str(message)?;
        let fields = [
            self.heap.alloc_str(filename)?,
            self.try_int(location.line)?,
            self.try_int(location.offset)?,
            match &location.text {
                Some(text) => self.heap.alloc_str(text)?,
                None => Value::NONE,
            },
            self.try_int(location.end_line)?,
            self.try_int(location.end_offset)?,
        ];
        let details = self.heap.alloc_tuple(&fields)?;
        Ok(self.structured_error(kind, &[message, details], |exc| {
            exc.value = message;
            exc.set_location(fields);
        }))
    }
}
