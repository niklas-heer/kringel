//! `super`.

use crate::error::{ErrorKind, Raised};
use crate::heap::{CellObject, Super, Type, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::descriptor::known_instance;
use crate::types::shape::Symbol;
use crate::types::{PropertySpec, Special, TypeSpec, attribute, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static SUPER: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest(),
        new_super,
    )),
    methods: &[
        &methods::REPR,
        &attribute::GET_ATTRIBUTE,
        &NativeSpec::new(
            "__get__",
            Parameters::positional(&["self", "instance", "owner"]).optional(1),
            |vm, args| {
                let (value, object) = (args.receiver(vm), known_instance(vm, args)?);
                vm.bind_super(value, object)
            },
        ),
    ],
    properties: &[
        PropertySpec::member("__thisclass__", |vm, args| {
            let class = vm.object::<Super>(args.receiver(vm))?.class;
            Ok(vm.type_value(class))
        }),
        PropertySpec::member("__self__", |vm, args| {
            let object = vm.object::<Super>(args.receiver(vm))?.object;
            Ok(if object == Value::UNSET {
                Value::NONE
            } else {
                object
            })
        }),
        PropertySpec::member("__self_class__", |vm, args| {
            let known = vm.object::<Super>(args.receiver(vm))?;
            Ok(if known.object == Value::UNSET {
                Value::NONE
            } else {
                vm.type_value(known.object_type)
            })
        }),
    ],
    ..TypeSpec::built_in(TypeId::SUPER)
};

/// `super()`, `super(class)` or `super(class, object)`. `CPython` does this in `__init__`,
/// but no program can see a difference without subclasses of `super`.
fn new_super(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    args.class(vm, TypeId::SUPER)?;
    let count = args.rest_len();
    if count > 2 {
        return Err(Raised::type_error(format!(
            "super() expected at most 2 arguments, got {count}"
        )));
    }
    let (id, object) = match args.rest(vm, 0) {
        Some(class) => {
            let Some(id) = vm.heap.get::<Type>(class).map(|class| class.id) else {
                let given = vm.type_name(class);
                return Err(Raised::type_error(format!(
                    "super() argument 1 must be a type, not {given}"
                )));
            };
            let object = args.rest(vm, 1).filter(|&object| object != Value::NONE);
            (id, object.unwrap_or(Value::UNSET))
        }
        None => surrounding_class(vm)?,
    };
    vm.new_super(id, object)
}

/// Finds what `super()` without arguments means: the class around the running method, and
/// the first argument of that method.
fn surrounding_class(vm: &Vm) -> Result<(TypeId, Value), Raised> {
    let error = |message: &str| Err(Raised::new(ErrorKind::RuntimeError, message));
    let Some(caller) = vm.interpreter.running_method() else {
        return error("super(): no arguments");
    };
    let mut object = caller.first;
    if caller.is_first_in_cell {
        object = vm.object::<CellObject>(object)?.value;
    }
    if object == Value::UNSET {
        return error("super(): arg[0] deleted");
    }
    let Some(cell) = caller.class_cell else {
        return error("super(): __class__ cell not found");
    };
    let class = vm.object::<CellObject>(cell)?.value;
    if class == Value::UNSET {
        return error("super(): empty __class__ cell");
    }
    let Some(id) = vm.heap.get::<Type>(class).map(|class| class.id) else {
        let given = vm.type_name(class);
        return error(&format!("super(): __class__ is not a type ({given})"));
    };
    Ok((id, object))
}

/// An attribute that `super` has found, before anything is bound.
pub struct Inherited {
    pub attribute: Value,
    /// Unset if the attribute is read from a class.
    pub object: Value,
    pub owner: TypeId,
}

impl Vm {
    fn new_super(&mut self, class: TypeId, object: Value) -> Result<Value, Raised> {
        let object_type = if object == Value::UNSET {
            TypeId::UNSET
        } else {
            self.super_owner(class, object)?
        };
        Ok(self.heap.alloc(Super {
            class,
            object_type,
            object,
        }))
    }

    /// The class whose order `super(class, object)` follows.
    fn super_owner(&mut self, class: TypeId, object: Value) -> Result<TypeId, Raised> {
        if let Some(object) = self.heap.get::<Type>(object)
            && self.is_subclass(object.id, class)
        {
            return Ok(object.id);
        }
        let owner = self.type_of(object);
        if self.is_subclass(owner, class) {
            return Ok(owner);
        }
        // A stand-in for another object can say what it is with `__class__`.
        if let Some(claimed) = self.find_attr(object, Special::Class.symbol())?
            && let Some(claimed) = self.heap.get::<Type>(claimed).map(|class| class.id)
            && self.is_subclass(claimed, class)
        {
            return Ok(claimed);
        }
        Err(Raised::type_error(
            "super(type, obj): obj must be an instance or subtype of type",
        ))
    }

    /// `super.__get__`: gives an unbound `super` its object.
    pub fn bind_super(&mut self, value: Value, object: Value) -> Result<Value, Raised> {
        let known = self.object::<Super>(value)?;
        if object == Value::UNSET || known.object != Value::UNSET {
            return Ok(value);
        }
        let class = known.class;
        self.new_super(class, object)
    }

    /// Searches the classes after the one of a `super` object. Returns `None` if they do not
    /// have the attribute, so that the object itself comes next.
    pub fn find_inherited(
        &mut self,
        value: Value,
        name: Symbol,
    ) -> Result<Option<Inherited>, Raised> {
        let &Super {
            class,
            object_type: owner,
            object,
        } = self.object::<Super>(value)?;
        if object == Value::UNSET || name == Special::Class.symbol() {
            return Ok(None);
        }
        let owner_type = self.type_object(owner);
        if !owner_type.filled || !self.type_object(owner_type.layout).filled {
            self.ensure_mro_filled(owner)?;
        }
        let order = self.type_object(owner).mro.iter();
        let mut later = order.skip_while(|&&id| id != class).skip(1);
        let Some(attribute) = later.find_map(|&base| self.type_object(base).attributes.get(name))
        else {
            return Ok(None);
        };
        let itself = self.heap.get::<Type>(object).map(|class| class.id);
        Ok(Some(Inherited {
            attribute,
            object: if itself == Some(owner) {
                Value::UNSET
            } else {
                object
            },
            owner,
        }))
    }
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let known = vm.object::<Super>(value)?;
    let class = &vm.type_object(known.class).name;
    let text = if known.object == Value::UNSET {
        format!("<super: <class '{class}'>, NULL>")
    } else {
        let object = &vm.type_object(known.object_type).name;
        format!("<super: <class '{class}'>, <{object} object>>")
    };
    vm.heap.alloc_str(&text)
}
