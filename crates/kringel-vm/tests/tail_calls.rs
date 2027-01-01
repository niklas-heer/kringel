//! Verifies that every bytecode operation and every handler exit path runs in constant Rust
//! stack space, so a missing sibling tail call fails loudly in release builds.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::panic,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "integration test assembling synthetic bytecode tables with small constants"
)]

#[allow(
    dead_code,
    reason = "only a subset of shared test helpers is used here"
)]
mod programs;

use std::hint::black_box;
use std::io::{self, Write};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread;

use kringel_bytecode::{Constant, Function, Instruction, LineEntry, Op, Program, VerifiedProgram};
use kringel_vm::{Engine, ErrorKind, RunError};
use programs::{Output, abc, function, module, wide};

const NONE: i32 = 0;
const FALSE: i32 = 1;
const TRUE: i32 = 2;

/// Records the stack pointer inside `Write::write` on every `print(...)` call.
///
/// Both `print(1)` before a loop and `print(2)` after it run at the same Python call depth.
/// If any handler executed between them failed to emit a sibling tail call, its stack frame
/// stays on the Rust stack until `Vm::execute` returns, shifting the second stack pointer.
#[derive(Clone, Default)]
struct StackProbe(Arc<Mutex<Vec<usize>>>);

impl StackProbe {
    fn take(&self) -> Vec<usize> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl Write for StackProbe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let marker = 0_usize;
        let sp = black_box(ptr::from_ref(&marker)).addr();
        self.0.lock().unwrap().push(sp);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Shared table indexes used by every generated program in this test.
const G_PRINT: i32 = 0;
const G_VAR: i32 = 1;
const G_LEN: i32 = 2;
const G_STR: i32 = 3;
const G_RANGE: i32 = 4;
const G_OBJECT: i32 = 5;
const G_PROPERTY: i32 = 6;
const G_INT: i32 = 7;
const G_SORTED: i32 = 8;
const G_LIST: i32 = 9;
const G_STATICMETHOD: i32 = 10;
const G_CLASSMETHOD: i32 = 11;

const GLOBALS: &[&str] = &[
    "print",
    "g",
    "len",
    "str",
    "range",
    "object",
    "property",
    "int",
    "sorted",
    "list",
    "staticmethod",
    "classmethod",
];

// `Program::names` indexes.
const N_X: u32 = 0;
const N_Y: u32 = 1;
const N_M: u32 = 2;
const N_INIT: u32 = 3;
const N_MATMUL: u32 = 4;
const N_IMATMUL: u32 = 5;
const N_NEXT: u32 = 6;
const N_ITER: u32 = 7;
const N_GETITEM: u32 = 8;
const N_SETITEM: u32 = 9;
const N_GETATTR: u32 = 10;
const N_SETATTR: u32 = 11;
const N_CALL: u32 = 12;
const N_NEW: u32 = 13;
const N_CLS_VAL: u32 = 14;
const N_PROP: u32 = 15;
const N_APPEND: u32 = 16;
const N_GET: u32 = 17;
const N_UPPER: u32 = 18;
const N_A: u32 = 19;
const N_B: u32 = 20;
const N_C: u32 = 21;
const N_D: u32 = 22;
const N_E: u32 = 23;
const N_FN_ATTR: u32 = 24;
const N_CLS_ATTR: u32 = 25;
const N_SM: u32 = 26;
const N_CM: u32 = 27;
const N_MRO: u32 = 28;
const N_PROP_CL: u32 = 29;
const N_PROP_ERR: u32 = 30;
const N_PROP_REC: u32 = 31;
const N_ENTER: u32 = 32;

const NAMES: &[&str] = &[
    "x",
    "y",
    "m",
    "__init__",
    "__matmul__",
    "__imatmul__",
    "__next__",
    "__iter__",
    "__getitem__",
    "__setitem__",
    "__getattr__",
    "__setattr__",
    "__call__",
    "__new__",
    "cls_val",
    "prop",
    "append",
    "get",
    "upper",
    "a",
    "b",
    "c",
    "d",
    "e",
    "fn_attr",
    "cls_attr",
    "sm",
    "cm",
    "mro",
    "prop_cl",
    "prop_err",
    "prop_rec",
    "__enter__",
];

// `Function::sites` in the module maps site `i` directly to `NAMES[i]`.
const S_X: u16 = N_X as u16;
const S_Y: u16 = N_Y as u16;
const S_M: u16 = N_M as u16;
const S_CLS_VAL: u16 = N_CLS_VAL as u16;
const S_PROP: u16 = N_PROP as u16;
const S_APPEND: u16 = N_APPEND as u16;
const S_GET: u16 = N_GET as u16;
const S_UPPER: u16 = N_UPPER as u16;
const S_A: u16 = N_A as u16;
const S_B: u16 = N_B as u16;
const S_C: u16 = N_C as u16;
const S_D: u16 = N_D as u16;
const S_E: u16 = N_E as u16;
const S_FN_ATTR: u16 = N_FN_ATTR as u16;
const S_CLS_ATTR: u16 = N_CLS_ATTR as u16;
const S_SM: u16 = N_SM as u16;
const S_CM: u16 = N_CM as u16;
const S_MRO: u16 = N_MRO as u16;
const S_PROP_CL: u16 = N_PROP_CL as u16;
const S_PROP_ERR: u16 = N_PROP_ERR as u16;
const S_PROP_REC: u16 = N_PROP_REC as u16;

// `Program::constants` indexes.
const C_HI: i32 = 0;
const C_LO: i32 = 1;
const C_F1: i32 = 2;
const C_F2: i32 = 3;
const C_BIG: i32 = 4;
const C_EMPTY_TUPLE: i32 = 5;
const C_CLASS_NAME: i32 = 6;
const C_KW_B: i32 = 7;
const C_KW_TUPLE_B: i32 = 8;
const C_KW_REVERSE: i32 = 9;
const C_KW_TUPLE_REVERSE: i32 = 10;
const C_FMT_SPEC: i32 = 11;
const C_KEY_B: i32 = 12;
const C_TUPLE_ONE: i32 = 13;

// `Program::functions` indexes (0 is `<module>`).
const FN_PLAIN: i32 = 1;
const FN_KW: i32 = 2;
const FN_LARGE: i32 = 3;
const FN_INIT: i32 = 4;
const FN_INIT_DEFAULT: i32 = 5;
const FN_METHOD: i32 = 6;
const FN_RET_ONE: i32 = 7;
const FN_RET_SELF: i32 = 8;
const FN_GETITEM: i32 = 9;
const FN_SETITEM: i32 = 10;
const FN_GETATTR: i32 = 11;
const FN_SETATTR: i32 = 12;
const FN_NEW: i32 = 13;
const FN_PROP_GET: i32 = 14;
const FN_PROP_SET: i32 = 15;
const FN_CLASS_RICH: i32 = 16;
const FN_CLASS_PLAIN: i32 = 17;
const FN_CLASS_DYNAMIC: i32 = 18;
const FN_CLASS_CUSTOM_NEW: i32 = 19;
const FN_CLASS_NONPLAIN_INIT: i32 = 20;
const FN_CLOSURE: i32 = 21;
const FN_CLASS_NS_LOOP: i32 = 22;
const FN_RECURSE: i32 = 23;
const FN_CLASS_EMPTY: i32 = 24;
const FN_INIT_NON_NONE: i32 = 25;
const FN_CLASS_WRONG_INIT: i32 = 26;
const FN_PROP_GET_CLOSURE: i32 = 27;
const FN_PROP_SET_CLOSURE: i32 = 28;
const FN_PROP_GET_ERR: i32 = 29;
const FN_PROP_SET_ERR: i32 = 30;
const FN_PROP_GET_REC: i32 = 31;
const FN_PROP_SET_REC: i32 = 32;
const FN_CLASS_WITH_PROPERTY: i32 = 33;

// Registers reserved for the loop harness in `<module>`.
const R_I: u16 = 0;
const R_LIMIT: u16 = 1;
const R_ONE: u16 = 2;
const R_COND: u16 = 3;
const R_PRINT: u16 = 4;
const R_PRINT_ARG: u16 = 5;
// Case registers start at 6 (up to 31).
const R0: u16 = 6;
const R1: u16 = 7;
const R2: u16 = 8;
const R3: u16 = 9;
const R4: u16 = 10;
const R5: u16 = 11;
const R6: u16 = 12;
const R7: u16 = 13;
const R8: u16 = 14;
const R9: u16 = 15;
const R10: u16 = 16;
const R11: u16 = 17;
const R12: u16 = 18;
const R13: u16 = 19;
const R14: u16 = 20;
const R15: u16 = 21;
const MODULE_REGS: u16 = 32;

fn constants() -> Vec<Constant> {
    vec![
        Constant::Str("hi".to_owned()),
        Constant::Str("lo".to_owned()),
        Constant::Float(1.5_f64.to_bits()),
        Constant::Float(2.5_f64.to_bits()),
        Constant::Int("10000000000000000".to_owned()),
        Constant::Tuple(vec![]),
        Constant::Str("C".to_owned()),
        Constant::Str("b".to_owned()),
        Constant::Tuple(vec![C_KW_B as u32]),
        Constant::Str("reverse".to_owned()),
        Constant::Tuple(vec![C_KW_REVERSE as u32]),
        Constant::Str("d".to_owned()),
        Constant::Str("b".to_owned()),
        Constant::Tuple(vec![C_HI as u32]),
    ]
}

fn with_sites(mut f: Function) -> Function {
    f.sites = (0..NAMES.len() as u32).collect();
    f
}

fn helper_functions() -> Vec<Function> {
    // 1: def plain(a): return a
    let f_plain = function("plain", 1, &["a"], 1, vec![abc(Op::Return, 0, 0, 0)]);

    // 2: def kw(a, b): return a + b
    let f_kw = function(
        "kw",
        2,
        &["a", "b"],
        3,
        vec![abc(Op::Add, 2, 0, 1), abc(Op::Return, 2, 0, 0)],
    );

    // 3: def large(a): (300 registers, forces `grow_stack`) return a
    let f_large = function("large", 1, &["a"], 300, vec![abc(Op::Return, 0, 0, 0)]);

    // 4: def __init__(self, v): self.x = v; return None
    let f_init = with_sites(function(
        "__init__",
        2,
        &["self", "v"],
        3,
        vec![
            abc(Op::SetAttr, 0, 1, S_X),
            wide(Op::LoadSpecial, 2, NONE),
            abc(Op::Return, 2, 0, 0),
        ],
    ));

    // 5: def __init__(self, v=1): return None (defaults set at class definition)
    let f_init_default = function(
        "__init__",
        2,
        &["self", "v"],
        3,
        vec![wide(Op::LoadSpecial, 2, NONE), abc(Op::Return, 2, 0, 0)],
    );

    // 6: def m(self, v): return v
    let f_method = function("m", 2, &["self", "v"], 2, vec![abc(Op::Return, 1, 0, 0)]);

    // 7: def ret_one(self, other): return 1
    let f_ret_one = function(
        "ret_one",
        2,
        &["self", "other"],
        3,
        vec![wide(Op::LoadInt, 2, 1), abc(Op::Return, 2, 0, 0)],
    );

    // 8: def ret_self(self): return self
    let f_ret_self = function("ret_self", 1, &["self"], 1, vec![abc(Op::Return, 0, 0, 0)]);

    // 9: def __getitem__(self, k): return k
    let f_getitem = function(
        "__getitem__",
        2,
        &["self", "k"],
        2,
        vec![abc(Op::Return, 1, 0, 0)],
    );

    // 10: def __setitem__(self, k, v): return None
    let f_setitem = function(
        "__setitem__",
        3,
        &["self", "k", "v"],
        4,
        vec![wide(Op::LoadSpecial, 3, NONE), abc(Op::Return, 3, 0, 0)],
    );

    // 11: def __getattr__(self, name): return 42
    let f_getattr = function(
        "__getattr__",
        2,
        &["self", "name"],
        3,
        vec![wide(Op::LoadInt, 2, 42), abc(Op::Return, 2, 0, 0)],
    );

    // 12: def __setattr__(self, name, value): return None
    let f_setattr = function(
        "__setattr__",
        3,
        &["self", "name", "value"],
        4,
        vec![wide(Op::LoadSpecial, 3, NONE), abc(Op::Return, 3, 0, 0)],
    );

    // 13: def __new__(cls): return object.__new__(cls)
    let f_new = with_sites(function(
        "__new__",
        1,
        &["cls"],
        4,
        vec![
            wide(Op::LoadGlobal, 1, G_OBJECT),
            abc(Op::GetAttr, 1, 1, N_NEW as u16),
            abc(Op::Move, 2, 0, 0),
            abc(Op::Call, 1, 1, 1),
            abc(Op::Return, 1, 0, 0),
        ],
    ));

    // 14: def prop_get(self): return 7
    let f_prop_get = function(
        "prop_get",
        1,
        &["self"],
        2,
        vec![wide(Op::LoadInt, 1, 7), abc(Op::Return, 1, 0, 0)],
    );

    // 15: def prop_set(self, v): return None
    let f_prop_set = function(
        "prop_set",
        2,
        &["self", "v"],
        3,
        vec![wide(Op::LoadSpecial, 2, NONE), abc(Op::Return, 2, 0, 0)],
    );

    // 16: Rich class body defining __init__, m, __matmul__, __imatmul__, __next__, __iter__,
    //     __getitem__, __setitem__, __call__, cls_val, prop.
    let f_class_rich = function(
        "Rich",
        1,
        &["ns"],
        6,
        vec![
            wide(Op::MakeFunction, 1, FN_INIT),
            wide(Op::StoreNamespace, 1, N_INIT as i32),
            wide(Op::MakeFunction, 1, FN_METHOD),
            wide(Op::StoreNamespace, 1, N_M as i32),
            wide(Op::MakeFunction, 1, FN_RET_ONE),
            wide(Op::StoreNamespace, 1, N_MATMUL as i32),
            wide(Op::StoreNamespace, 1, N_IMATMUL as i32),
            wide(Op::MakeFunction, 1, FN_PROP_GET),
            wide(Op::StoreNamespace, 1, N_NEXT as i32),
            wide(Op::MakeFunction, 1, FN_RET_SELF),
            wide(Op::StoreNamespace, 1, N_ITER as i32),
            wide(Op::StoreNamespace, 1, N_ENTER as i32),
            wide(Op::MakeFunction, 1, FN_GETITEM),
            wide(Op::StoreNamespace, 1, N_GETITEM as i32),
            wide(Op::MakeFunction, 1, FN_SETITEM),
            wide(Op::StoreNamespace, 1, N_SETITEM as i32),
            wide(Op::MakeFunction, 1, FN_METHOD),
            wide(Op::StoreNamespace, 1, N_CALL as i32),
            wide(Op::LoadInt, 1, 99),
            wide(Op::StoreNamespace, 1, N_CLS_VAL as i32),
            // prop = property(prop_get, prop_set)
            wide(Op::LoadGlobal, 1, G_PROPERTY),
            wide(Op::MakeFunction, 2, FN_PROP_GET),
            wide(Op::MakeFunction, 3, FN_PROP_SET),
            abc(Op::Call, 1, 1, 2),
            wide(Op::StoreNamespace, 1, N_PROP as i32),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    // 17: Plain class body with default object.__init__ and no methods.
    let f_class_plain = function(
        "Plain",
        1,
        &["ns"],
        2,
        vec![wide(Op::LoadSpecial, 1, NONE), abc(Op::Return, 1, 0, 0)],
    );

    // 18: Dynamic class with __getattr__ and __setattr__.
    let f_class_dynamic = function(
        "Dynamic",
        1,
        &["ns"],
        2,
        vec![
            wide(Op::MakeFunction, 1, FN_GETATTR),
            wide(Op::StoreNamespace, 1, N_GETATTR as i32),
            wide(Op::MakeFunction, 1, FN_SETATTR),
            wide(Op::StoreNamespace, 1, N_SETATTR as i32),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    // 19: Class with custom __new__.
    let f_class_custom_new = function(
        "CustomNew",
        1,
        &["ns"],
        2,
        vec![
            wide(Op::MakeFunction, 1, FN_NEW),
            wide(Op::StoreNamespace, 1, N_NEW as i32),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    // 20: Class with non-plain __init__(self, v=1).
    let f_class_nonplain_init = function(
        "NonPlainInit",
        1,
        &["ns"],
        4,
        vec![
            wide(Op::MakeFunction, 1, FN_INIT_DEFAULT),
            wide(Op::LoadInt, 2, 1),
            abc(Op::BuildTuple, 2, 2, 1),
            abc(Op::SetDefaults, 1, 2, 0),
            wide(Op::StoreNamespace, 1, N_INIT as i32),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    // 21: Closure function with 1 free variable in r[0].
    let mut f_closure = function(
        "closure",
        0,
        &[],
        2,
        vec![abc(Op::LoadCell, 1, 0, 0), abc(Op::Return, 1, 0, 0)],
    );
    f_closure.first_free = 0;
    f_closure.free = vec!["c".to_owned()];

    // 22: Class body that runs StoreNamespace, LoadNamespace, DeleteNamespace in a loop
    //     between `print(1)` and `print(2)` to verify all namespace ops tail-call.
    let f_class_ns_loop = function(
        "NsLoop",
        1,
        &["ns"],
        8,
        vec![
            // print(1)
            wide(Op::LoadGlobal, 4, G_PRINT),
            wide(Op::LoadInt, 5, 1),
            abc(Op::Call, 4, 4, 1),
            // i = 0; limit = 200; one = 1
            wide(Op::LoadInt, 1, 0),
            wide(Op::LoadInt, 2, if cfg!(miri) { 2 } else { 200 }),
            wide(Op::LoadInt, 3, 1),
            // loop (idx 6):
            wide(Op::StoreNamespace, 1, N_X as i32),
            wide(Op::LoadNamespace, 6, N_X as i32),
            wide(Op::DeleteNamespace, 0, N_X as i32),
            abc(Op::Add, 1, 1, 3),
            abc(Op::Lt, 7, 1, 2),
            wide(Op::JumpIfTrue, 7, -6),
            // print(2)
            wide(Op::LoadGlobal, 4, G_PRINT),
            wide(Op::LoadInt, 5, 2),
            abc(Op::Call, 4, 4, 1),
            wide(Op::LoadSpecial, 6, NONE),
            abc(Op::Return, 6, 0, 0),
        ],
    );

    // 23: def recurse(n): return 0 if n == 0 else recurse(n - 1) (forces frames Vec growth)
    let f_recurse = function(
        "recurse",
        1,
        &["n"],
        4,
        vec![
            wide(Op::LoadInt, 1, 0),
            abc(Op::Eq, 2, 0, 1),
            wide(Op::JumpIfFalse, 2, 1),
            abc(Op::Return, 1, 0, 0),
            wide(Op::LoadGlobal, 1, G_VAR),
            wide(Op::LoadInt, 2, 1),
            abc(Op::Sub, 2, 0, 2),
            abc(Op::Call, 1, 1, 1),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    // 24: Empty class body (fast `MakeClass` inside a loop).
    let f_class_empty = function(
        "Empty",
        1,
        &["ns"],
        2,
        vec![wide(Op::LoadSpecial, 1, NONE), abc(Op::Return, 1, 0, 0)],
    );

    // 25: def __init__(self): return 42 (exercises `fail_wrong_init`).
    let f_init_non_none = function(
        "__init__",
        1,
        &["self"],
        2,
        vec![wide(Op::LoadInt, 1, 42), abc(Op::Return, 1, 0, 0)],
    );

    // 26: Class whose `__init__` returns a non-`None` integer.
    let f_class_wrong_init = function(
        "WrongInit",
        1,
        &["ns"],
        2,
        vec![
            wide(Op::MakeFunction, 1, FN_INIT_NON_NONE),
            wide(Op::StoreNamespace, 1, N_INIT as i32),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    // 27: Closure property getter with 1 free variable in r[1]: returns cell value.
    let mut f_prop_get_closure = function(
        "prop_get_cl",
        1,
        &["self"],
        3,
        vec![abc(Op::LoadCell, 2, 1, 0), abc(Op::Return, 2, 0, 0)],
    );
    f_prop_get_closure.first_free = 1;
    f_prop_get_closure.free = vec!["c".to_owned()];

    // 28: Closure property setter with 1 free variable in r[2]: stores value, returns 99.
    let mut f_prop_set_closure = function(
        "prop_set_cl",
        2,
        &["self", "v"],
        4,
        vec![
            abc(Op::StoreCell, 2, 1, 0),
            wide(Op::LoadInt, 3, 99),
            abc(Op::Return, 3, 0, 0),
        ],
    );
    f_prop_set_closure.first_free = 2;
    f_prop_set_closure.free = vec!["c".to_owned()];

    // 29: Property getter raising ZeroDivisionError at line 42.
    let mut f_prop_get_err = function(
        "prop_get_err",
        1,
        &["self"],
        3,
        vec![
            wide(Op::LoadInt, 1, 1),
            wide(Op::LoadInt, 2, 0),
            abc(Op::FloorDiv, 1, 1, 2),
            abc(Op::Return, 1, 0, 0),
        ],
    );
    f_prop_get_err.lines = vec![LineEntry { start: 0, line: 42 }];

    // 30: Property setter raising ZeroDivisionError at line 43.
    let mut f_prop_set_err = function(
        "prop_set_err",
        2,
        &["self", "v"],
        4,
        vec![
            wide(Op::LoadInt, 2, 1),
            wide(Op::LoadInt, 3, 0),
            abc(Op::FloorDiv, 2, 2, 3),
            abc(Op::Return, 2, 0, 0),
        ],
    );
    f_prop_set_err.lines = vec![LineEntry { start: 0, line: 43 }];

    // 31: Recursive property getter: return self.prop_rec
    let f_prop_get_rec = with_sites(function(
        "prop_get_rec",
        1,
        &["self"],
        2,
        vec![abc(Op::GetAttr, 1, 0, S_PROP_REC), abc(Op::Return, 1, 0, 0)],
    ));

    // 32: Recursive property setter: self.prop_rec = v; return None
    let f_prop_set_rec = with_sites(function(
        "prop_set_rec",
        2,
        &["self", "v"],
        3,
        vec![
            abc(Op::SetAttr, 0, 1, S_PROP_REC),
            wide(Op::LoadSpecial, 2, NONE),
            abc(Op::Return, 2, 0, 0),
        ],
    ));

    // 33: Class body for the tests of cached attributes: cls_val, sm, cm, m, prop, prop_cl, prop_err, prop_rec.
    let f_class_s4 = function(
        "Cached",
        1,
        &["ns"],
        7,
        vec![
            wide(Op::LoadInt, 1, 42),
            wide(Op::StoreNamespace, 1, N_CLS_VAL as i32),
            // sm = staticmethod(plain)
            wide(Op::LoadGlobal, 1, G_STATICMETHOD),
            wide(Op::MakeFunction, 2, FN_PLAIN),
            abc(Op::Call, 1, 1, 1),
            wide(Op::StoreNamespace, 1, N_SM as i32),
            // cm = classmethod(method)
            wide(Op::LoadGlobal, 1, G_CLASSMETHOD),
            wide(Op::MakeFunction, 2, FN_METHOD),
            abc(Op::Call, 1, 1, 1),
            wide(Op::StoreNamespace, 1, N_CM as i32),
            // m = method
            wide(Op::MakeFunction, 1, FN_METHOD),
            wide(Op::StoreNamespace, 1, N_M as i32),
            // prop = property(prop_get, prop_set)
            wide(Op::LoadGlobal, 1, G_PROPERTY),
            wide(Op::MakeFunction, 2, FN_PROP_GET),
            wide(Op::MakeFunction, 3, FN_PROP_SET),
            abc(Op::Call, 1, 1, 2),
            wide(Op::StoreNamespace, 1, N_PROP as i32),
            // prop_cl = property(closure_get, closure_set)
            wide(Op::LoadInt, 4, 5),
            abc(Op::MakeCell, 4, 1, 0),
            wide(Op::LoadGlobal, 1, G_PROPERTY),
            wide(Op::MakeFunction, 2, FN_PROP_GET_CLOSURE),
            abc(Op::SetClosure, 2, 4, 1),
            wide(Op::MakeFunction, 3, FN_PROP_SET_CLOSURE),
            abc(Op::SetClosure, 3, 4, 1),
            abc(Op::Call, 1, 1, 2),
            wide(Op::StoreNamespace, 1, N_PROP_CL as i32),
            // prop_err = property(prop_get_err, prop_set_err)
            wide(Op::LoadGlobal, 1, G_PROPERTY),
            wide(Op::MakeFunction, 2, FN_PROP_GET_ERR),
            wide(Op::MakeFunction, 3, FN_PROP_SET_ERR),
            abc(Op::Call, 1, 1, 2),
            wide(Op::StoreNamespace, 1, N_PROP_ERR as i32),
            // prop_rec = property(prop_get_rec, prop_set_rec)
            wide(Op::LoadGlobal, 1, G_PROPERTY),
            wide(Op::MakeFunction, 2, FN_PROP_GET_REC),
            wide(Op::MakeFunction, 3, FN_PROP_SET_REC),
            abc(Op::Call, 1, 1, 2),
            wide(Op::StoreNamespace, 1, N_PROP_REC as i32),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Return, 1, 0, 0),
        ],
    );

    vec![
        f_plain,
        f_kw,
        f_large,
        f_init,
        f_init_default,
        f_method,
        f_ret_one,
        f_ret_self,
        f_getitem,
        f_setitem,
        f_getattr,
        f_setattr,
        f_new,
        f_prop_get,
        f_prop_set,
        f_class_rich,
        f_class_plain,
        f_class_dynamic,
        f_class_custom_new,
        f_class_nonplain_init,
        f_closure,
        f_class_ns_loop,
        f_recurse,
        f_class_empty,
        f_init_non_none,
        f_class_wrong_init,
        f_prop_get_closure,
        f_prop_set_closure,
        f_prop_get_err,
        f_prop_set_err,
        f_prop_get_rec,
        f_prop_set_rec,
        f_class_s4,
    ]
}

fn build_program(mut module_instructions: Vec<Instruction>) -> VerifiedProgram {
    // Bytecode verification forbids two attribute/method instructions from sharing one site
    // index; rewrite each `c` operand (which holds a `NAMES` index) to its own fresh site.
    let mut sites = Vec::new();
    for ins in &mut module_instructions {
        if matches!(ins.op, Op::GetAttr | Op::SetAttr | Op::LoadMethod) {
            let site = sites.len() as u16;
            sites.push(u32::from(ins.c));
            ins.c = site;
        }
    }
    let mut main = module(MODULE_REGS, module_instructions);
    main.sites = sites;
    main.locals = (0..MODULE_REGS).map(|i| format!("r{i}")).collect();
    let mut functions = vec![main];
    functions.extend(helper_functions());
    let program = Program {
        file_name: "tail_calls.py".to_owned(),
        globals: GLOBALS.iter().map(|&s| s.to_owned()).collect(),
        names: NAMES.iter().map(|&s| s.to_owned()).collect(),
        constants: constants(),
        functions,
    };
    kringel_bytecode::load(&program.to_bytes()).unwrap()
}

/// Emits instructions to build class `body_fn` and store it in `dst`, using `tmp..tmp+3`.
fn make_class(dst: u16, body_fn: i32, tmp: u16) -> Vec<Instruction> {
    vec![
        wide(Op::MakeFunction, tmp, body_fn),
        wide(Op::LoadConst, tmp + 1, C_CLASS_NAME),
        wide(Op::LoadConst, tmp + 2, C_EMPTY_TUPLE),
        abc(Op::MakeClass, dst, tmp, 0),
    ]
}

const fn print_marker(marker: i32) -> [Instruction; 3] {
    [
        wide(Op::LoadGlobal, R_PRINT, G_PRINT),
        wide(Op::LoadInt, R_PRINT_ARG, marker),
        abc(Op::Call, R_PRINT, R_PRINT, 1),
    ]
}

fn wrap_in_loop(
    setup: Vec<Instruction>,
    body: Vec<Instruction>,
    iterations: i32,
) -> VerifiedProgram {
    let mut code = setup;
    code.extend(print_marker(1));
    code.push(wide(Op::LoadInt, R_I, 0));
    code.push(wide(Op::LoadInt, R_LIMIT, iterations));
    code.push(wide(Op::LoadInt, R_ONE, 1));
    let loop_start = code.len();
    code.extend(body);
    code.push(abc(Op::Add, R_I, R_I, R_ONE));
    code.push(abc(Op::Lt, R_COND, R_I, R_LIMIT));
    let back = -((code.len() - loop_start + 1) as i32);
    code.push(wide(Op::JumpIfTrue, R_COND, back));
    code.extend(print_marker(2));
    code.push(wide(Op::LoadSpecial, R0, NONE));
    code.push(abc(Op::Return, R0, 0, 0));
    build_program(code)
}

fn assert_constant_stack(
    label: &str,
    setup: Vec<Instruction>,
    body: Vec<Instruction>,
    iterations: i32,
    collect_always: bool,
) {
    let program = wrap_in_loop(setup, body, iterations);
    assert_program_constant_stack(label, &program, collect_always);
}

fn assert_program_constant_stack(label: &str, program: &VerifiedProgram, collect_always: bool) {
    let probe = StackProbe::default();
    let mut engine = Engine::builder()
        .output(probe.clone())
        .collect_always(collect_always)
        .build();
    let result = engine.run(program);
    assert_eq!(result, Ok(()), "case {label} failed");
    let samples = probe.take();
    assert!(
        samples.len() >= 2,
        "case {label} recorded fewer than 2 probes: {samples:?}"
    );
    // Miri gives each stack frame a fresh allocation address and runs the trampoline loop.
    if !cfg!(miri) {
        let before = *samples.first().unwrap();
        let after = *samples.last().unwrap();
        assert_eq!(
            before,
            after,
            "case {label} grew the Rust stack by {} bytes (before={before:#x}, after={after:#x})",
            before.abs_diff(after),
        );
    }
}

/// Checks that `build.rs` enabled or disabled `kringel_tail_calls` exactly as specified.
#[test]
fn tail_calls_cfg_matches_build_settings() {
    let opt_level = env!("KRINGEL_OPT_LEVEL");
    let blocked_by_flags = env!("KRINGEL_TAIL_CALLS_BLOCKED_BY_FLAGS") == "1";
    let from_build = env!("KRINGEL_TAIL_CALLS_EXPECTED") == "1";
    let expected = cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
        && !cfg!(target_os = "windows")
        && matches!(opt_level, "2" | "3" | "s" | "z")
        && !cfg!(debug_assertions)
        && !cfg!(miri)
        && !cfg!(kringel_no_tail_calls)
        && !blocked_by_flags;
    let actual = cfg!(kringel_tail_calls);
    assert_eq!(
        actual, from_build,
        "kringel_tail_calls cfg disagrees with build.rs decision"
    );
    assert_eq!(
        actual, expected,
        "kringel_tail_calls mismatch (opt_level={opt_level:?}, blocked_by_flags={blocked_by_flags})"
    );
}

/// Verifies that a host crate compiled with `opt-level = 0` and `lto = "fat"` while
/// `kringel-vm` compiles with `opt-level = "z"` panics cleanly on first engine creation
/// (even on a 256 KiB thread stack) instead of overflowing the stack, and succeeds when
/// rebuilt with `--cfg kringel_no_tail_calls`.
///
/// Too slow for every check run because it compiles a separate host crate with LTO. Run with:
/// `cargo test --locked -p kringel-vm --test tail_calls host_opt_0_with_fat_lto_panics_on_first_engine -- --ignored`
#[test]
#[ignore = "builds a separate host crate with fat LTO; run with --ignored"]
fn host_opt_0_with_fat_lto_panics_on_first_engine() {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let vm_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_lock = vm_dir.join("../../Cargo.lock");
    let root = std::env::temp_dir().join(format!(
        "kringel-host-lto-check-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _cleanup = RemoveOnDrop(root.clone());
    fs::create_dir_all(root.join("src")).unwrap();
    if workspace_lock.exists() {
        fs::copy(&workspace_lock, root.join("Cargo.lock")).unwrap();
    }

    let manifest = format!(
        "[package]\n\
         name = \"kringel-host-lto-check\"\n\
         version = \"0.0.0\"\n\
         edition = \"2024\"\n\
         \n\
         [dependencies]\n\
         kringel-vm = {{ path = {:?} }}\n\
         \n\
         [profile.release]\n\
         opt-level = 0\n\
         lto = \"fat\"\n\
         codegen-units = 1\n\
         \n\
         [profile.release.package.kringel-vm]\n\
         opt-level = \"z\"\n",
        vm_dir.to_str().unwrap()
    );
    fs::write(root.join("Cargo.toml"), manifest).unwrap();
    fs::write(
        root.join("src/main.rs"),
        "fn main() {\n\
         \x20   let handle = std::thread::Builder::new()\n\
         \x20       .stack_size(256 * 1024)\n\
         \x20       .spawn(|| {\n\
         \x20           let _engine = kringel_vm::Engine::builder().build();\n\
         \x20       })\n\
         \x20       .unwrap();\n\
         \x20   if let Err(payload) = handle.join() {\n\
         \x20       std::panic::resume_unwind(payload);\n\
         \x20   }\n\
         }\n",
    )
    .unwrap();

    let cargo = env!("CARGO");
    let build = Command::new(cargo)
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target-broken"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .args(["build", "--release", "--offline"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "host build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let bin = root.join("target-broken/release/kringel-host-lto-check");
    let run = Command::new(&bin).output().unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success() && run.status.code().is_some(),
        "expected a clean panic (exit code), got status={:?}\nstderr:\n{stderr}",
        run.status
    );
    assert!(
        stderr.contains("did not emit tail calls")
            && stderr.contains("opt-level = 1")
            && stderr.contains("kringel_no_tail_calls"),
        "panic message missing expected guidance:\n{stderr}"
    );

    // Rebuilding with `--cfg kringel_no_tail_calls` must succeed without panicking.
    let build_safe = Command::new(cargo)
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target-safe"))
        .env("RUSTFLAGS", "--cfg kringel_no_tail_calls")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .args(["build", "--release", "--offline"])
        .output()
        .unwrap();
    assert!(
        build_safe.status.success(),
        "safe host build failed:\n{}",
        String::from_utf8_lossy(&build_safe.stderr)
    );
    let run_safe = Command::new(root.join("target-safe/release/kringel-host-lto-check"))
        .output()
        .unwrap();
    assert!(
        run_safe.status.success(),
        "host with --cfg kringel_no_tail_calls failed:\n{}",
        String::from_utf8_lossy(&run_safe.stderr)
    );
}

/// Exercises backward `Jump` (which closes every `for` and `while` loop) and backward
/// slow-path `JumpIfTrue` on an integer (through `op_other`), both with and without
/// `collect_always` so interrupt handling on backward jumps is also verified.
#[test]
fn backward_jumps_run_in_constant_stack() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };
    let start = || {
        let mut code = print_marker(1).to_vec();
        code.extend([
            wide(Op::LoadInt, R_I, 0),
            wide(Op::LoadInt, R_LIMIT, N),
            wide(Op::LoadInt, R_ONE, 1),
        ]);
        code
    };
    let finish = |mut code: Vec<Instruction>| {
        code.extend(print_marker(2));
        code.push(wide(Op::LoadSpecial, R0, NONE));
        code.push(abc(Op::Return, R0, 0, 0));
        build_program(code)
    };
    for collect_always in [false, true] {
        let mut code = start();
        let top = code.len() as i32;
        code.extend([
            abc(Op::Add, R_I, R_I, R_ONE),
            abc(Op::Lt, R_COND, R_I, R_LIMIT),
            wide(Op::JumpIfFalse, R_COND, 1),
        ]);
        let back = top - code.len() as i32 - 1;
        code.push(wide(Op::Jump, 0, back));
        assert_program_constant_stack(
            &format!("Jump back, collect_always={collect_always}"),
            &finish(code),
            collect_always,
        );

        let mut code = start();
        let top = code.len() as i32;
        code.push(abc(Op::Sub, R_LIMIT, R_LIMIT, R_ONE));
        let back = top - code.len() as i32 - 1;
        code.push(wide(Op::JumpIfTrue, R_LIMIT, back));
        assert_program_constant_stack(
            &format!("JumpIfTrue back with an int, collect_always={collect_always}"),
            &finish(code),
            collect_always,
        );
    }
}

/// Exercises `fail_wrong_init` when a bytecode `__init__` returns a non-`None` value.
#[test]
fn init_returning_non_none_raises_type_error() {
    let mut code = make_class(R0, FN_CLASS_WRONG_INIT, R1);
    code.push(abc(Op::Call, R0, R0, 0));
    code.push(abc(Op::Return, R0, 0, 0));
    let program = build_program(code);
    let mut engine = Engine::builder().output(StackProbe::default()).build();
    match engine.run(&program) {
        Err(RunError::Python(err)) => {
            assert_eq!(err.kind, Some(ErrorKind::TypeError));
            assert_eq!(err.message, "__init__() should return None, not 'int'");
        }
        other => panic!("expected TypeError for non-None __init__, got {other:?}"),
    }
}

const OP_PARTS: usize = 6;

fn check_ops_part(part: usize) {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };
    for (index, &op) in Op::ALL.iter().enumerate() {
        if index % OP_PARTS == part {
            check_single_op(op, N);
        }
    }
}

#[test]
fn every_op_in_op_all_part_1() {
    check_ops_part(0);
}

#[test]
fn every_op_in_op_all_part_2() {
    check_ops_part(1);
}

#[test]
fn every_op_in_op_all_part_3() {
    check_ops_part(2);
}

#[test]
fn every_op_in_op_all_part_4() {
    check_ops_part(3);
}

#[test]
fn every_op_in_op_all_part_5() {
    check_ops_part(4);
}

#[test]
fn every_op_in_op_all_part_6() {
    check_ops_part(5);
}

/// Exercises every single `Op` in `Op::ALL` (no wildcard arm so new ops cannot be skipped).
#[allow(non_snake_case, reason = "keeps existing N iteration constant name")]
fn check_single_op(op: Op, N: i32) {
    let label = format!("Op::{op:?}");
    match op {
        Op::LoadConst => {
            assert_constant_stack(
                &label,
                vec![],
                vec![wide(Op::LoadConst, R0, C_HI)],
                N,
                false,
            );
        }
        Op::LoadInt => {
            assert_constant_stack(&label, vec![], vec![wide(Op::LoadInt, R0, 42)], N, false);
        }
        Op::LoadSpecial => {
            assert_constant_stack(
                &label,
                vec![],
                vec![wide(Op::LoadSpecial, R0, TRUE)],
                N,
                false,
            );
        }
        Op::Move => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 7)],
                vec![abc(Op::Move, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::LoadGlobal => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R0, 1), wide(Op::StoreGlobal, R0, G_VAR)],
                vec![wide(Op::LoadGlobal, R1, G_VAR)],
                N,
                false,
            );
        }
        Op::StoreGlobal => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R0, 1)],
                vec![wide(Op::StoreGlobal, R0, G_VAR)],
                N,
                false,
            );
        }
        Op::DeleteGlobal => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R0, 1)],
                vec![
                    wide(Op::StoreGlobal, R0, G_VAR),
                    wide(Op::DeleteGlobal, 0, G_VAR),
                ],
                N,
                false,
            );
        }
        Op::CheckLocal => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R0, 1)],
                vec![abc(Op::CheckLocal, R0, 0, 0)],
                N,
                false,
            );
        }
        Op::DeleteLocal => {
            assert_constant_stack(
                &label,
                vec![],
                vec![wide(Op::LoadInt, R0, 1), abc(Op::DeleteLocal, R0, 0, 0)],
                N,
                false,
            );
        }
        Op::Add
        | Op::Sub
        | Op::Mul
        | Op::FloorDiv
        | Op::Mod
        | Op::Pow
        | Op::TrueDiv
        | Op::LShift
        | Op::RShift
        | Op::And
        | Op::Or
        | Op::Xor
        | Op::InPlaceAdd
        | Op::InPlaceSub
        | Op::InPlaceMul
        | Op::InPlaceFloorDiv
        | Op::InPlaceMod
        | Op::InPlacePow
        | Op::InPlaceTrueDiv
        | Op::InPlaceLShift
        | Op::InPlaceRShift
        | Op::InPlaceAnd
        | Op::InPlaceOr
        | Op::InPlaceXor
        | Op::Eq
        | Op::Ne
        | Op::Lt
        | Op::Le
        | Op::Gt
        | Op::Ge
        | Op::Is
        | Op::IsNot => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 9), wide(Op::LoadInt, R2, 2)],
                vec![abc(op, R0, R1, R2)],
                N,
                false,
            );
        }
        Op::MatMul | Op::InPlaceMatMul => {
            let mut setup = make_class(R1, FN_CLASS_RICH, R3);
            setup.extend([wide(Op::LoadInt, R2, 1), abc(Op::Call, R1, R1, 1)]);
            assert_constant_stack(&label, setup, vec![abc(op, R0, R1, R1)], N, false);
        }
        Op::In | Op::NotIn => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 1), abc(Op::BuildList, R2, R1, 1)],
                vec![abc(op, R0, R1, R2)],
                N,
                false,
            );
        }
        Op::Neg | Op::Pos | Op::Invert => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 5)],
                vec![abc(op, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::Not => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadSpecial, R1, TRUE)],
                vec![abc(Op::Not, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::Jump => {
            assert_constant_stack(&label, vec![], vec![wide(Op::Jump, 0, 0)], N, false);
        }
        Op::JumpIfFalse => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadSpecial, R0, FALSE)],
                vec![wide(Op::JumpIfFalse, R0, 0)],
                N,
                false,
            );
        }
        Op::JumpIfTrue => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadSpecial, R0, TRUE)],
                vec![wide(Op::JumpIfTrue, R0, 0)],
                N,
                false,
            );
        }
        Op::JumpIfSet => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R0, 1)],
                vec![wide(Op::JumpIfSet, R0, 0)],
                N,
                false,
            );
        }
        Op::MakeFunction => {
            assert_constant_stack(
                &label,
                vec![],
                vec![wide(Op::MakeFunction, R0, FN_PLAIN)],
                N,
                false,
            );
        }
        Op::Call | Op::Return => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R1, FN_PLAIN),
                    wide(Op::LoadInt, R2, 7),
                ],
                vec![abc(Op::Call, R0, R1, 1)],
                N,
                false,
            );
        }
        Op::MakeCell => {
            assert_constant_stack(&label, vec![], vec![abc(Op::MakeCell, R0, 0, 0)], N, false);
        }
        Op::LoadCell => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 5), abc(Op::MakeCell, R1, 1, 0)],
                vec![abc(Op::LoadCell, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::StoreCell => {
            assert_constant_stack(
                &label,
                vec![abc(Op::MakeCell, R0, 0, 0), wide(Op::LoadInt, R1, 5)],
                vec![abc(Op::StoreCell, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::DeleteCell => {
            assert_constant_stack(
                &label,
                vec![abc(Op::MakeCell, R0, 0, 0), wide(Op::LoadInt, R1, 5)],
                vec![abc(Op::StoreCell, R0, R1, 0), abc(Op::DeleteCell, R0, 0, 0)],
                N,
                false,
            );
        }
        Op::GetLen | Op::MatchMapping | Op::MatchSequence | Op::MatchKeys | Op::MatchClass => {
            assert_constant_stack(
                &label,
                vec![
                    abc(Op::BuildDict, R1, R1, 0),
                    wide(Op::LoadGlobal, R2, G_OBJECT),
                    abc(Op::BuildTuple, R3, R3, 0),
                ],
                vec![abc(op, R0, R1, if op == Op::MatchKeys { R3 } else { 0 })],
                N,
                false,
            );
        }
        Op::GetIter => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 1), abc(Op::BuildList, R2, R1, 1)],
                vec![abc(Op::GetIter, R0, R2, 0)],
                N,
                false,
            );
        }
        Op::ForIter => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadGlobal, R1, G_RANGE),
                    wide(Op::LoadInt, R2, 1000),
                    abc(Op::Call, R1, R1, 1),
                    abc(Op::GetIter, R1, R1, 0),
                ],
                vec![abc(Op::ForIter, R0, R1, 0), wide(Op::Jump, 0, 0)],
                N,
                false,
            );
        }
        Op::Unpack => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadInt, R1, 1),
                    wide(Op::LoadInt, R2, 2),
                    abc(Op::BuildTuple, R3, R1, 2),
                ],
                vec![abc(Op::Unpack, R4, R3, 2)],
                N,
                false,
            );
        }
        Op::UnpackRest => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadInt, R1, 1),
                    wide(Op::LoadInt, R2, 2),
                    wide(Op::LoadInt, R3, 3),
                    abc(Op::BuildTuple, R4, R1, 3),
                ],
                vec![abc(Op::UnpackRest, R5, R4, (1 << 8) | 1)],
                N,
                false,
            );
        }
        Op::BuildList | Op::BuildTuple | Op::BuildSet => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 1), wide(Op::LoadInt, R2, 2)],
                vec![abc(op, R0, R1, 2)],
                N,
                false,
            );
        }
        Op::BuildString => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadConst, R1, C_HI), wide(Op::LoadConst, R2, C_LO)],
                vec![abc(Op::BuildString, R0, R1, 2)],
                N,
                false,
            );
        }
        Op::BuildDict => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 1), wide(Op::LoadInt, R2, 2)],
                vec![abc(Op::BuildDict, R0, R1, 1)],
                N,
                false,
            );
        }
        Op::ListAppend => {
            assert_constant_stack(
                &label,
                vec![abc(Op::BuildList, R0, R1, 0), wide(Op::LoadInt, R1, 1)],
                vec![abc(Op::ListAppend, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::SetAdd => {
            assert_constant_stack(
                &label,
                vec![abc(Op::BuildSet, R0, R1, 0), wide(Op::LoadInt, R1, 1)],
                vec![abc(Op::SetAdd, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::DictSet => {
            assert_constant_stack(
                &label,
                vec![
                    abc(Op::BuildDict, R0, R1, 0),
                    wide(Op::LoadInt, R1, 1),
                    wide(Op::LoadInt, R2, 2),
                ],
                vec![abc(Op::DictSet, R0, R1, R2)],
                N,
                false,
            );
        }
        Op::ListExtend => {
            assert_constant_stack(
                &label,
                vec![
                    abc(Op::BuildList, R0, R1, 0),
                    wide(Op::LoadInt, R2, 1),
                    abc(Op::BuildTuple, R1, R2, 1),
                ],
                vec![abc(Op::ListExtend, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::SetUpdate => {
            assert_constant_stack(
                &label,
                vec![
                    abc(Op::BuildSet, R0, R1, 0),
                    wide(Op::LoadInt, R2, 1),
                    abc(Op::BuildTuple, R1, R2, 1),
                ],
                vec![abc(Op::SetUpdate, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::DictUpdate => {
            assert_constant_stack(
                &label,
                vec![
                    abc(Op::BuildDict, R0, R1, 0),
                    wide(Op::LoadInt, R2, 1),
                    wide(Op::LoadInt, R3, 2),
                    abc(Op::BuildDict, R1, R2, 1),
                ],
                vec![abc(Op::DictUpdate, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::KeywordsUpdate => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R0, FN_KW),
                    wide(Op::LoadConst, R4, C_KEY_B),
                    wide(Op::LoadInt, R5, 2),
                    abc(Op::BuildDict, R3, R4, 1),
                ],
                vec![
                    abc(Op::BuildDict, R2, R4, 0),
                    abc(Op::KeywordsUpdate, R2, R3, 0),
                ],
                N,
                false,
            );
        }
        Op::ListToTuple => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 1), abc(Op::BuildList, R2, R1, 1)],
                vec![abc(Op::ListToTuple, R0, R2, 0)],
                N,
                false,
            );
        }
        Op::FormatValue => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadInt, R1, 42),
                    wide(Op::LoadConst, R2, C_FMT_SPEC),
                ],
                vec![abc(Op::FormatValue, R0, R1, 4)],
                N,
                false,
            );
        }
        Op::BuildSlice => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadInt, R1, 0),
                    wide(Op::LoadInt, R2, 5),
                    wide(Op::LoadInt, R3, 1),
                ],
                vec![abc(Op::BuildSlice, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::GetItem => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadInt, R1, 7),
                    abc(Op::BuildList, R2, R1, 1),
                    wide(Op::LoadInt, R3, 0),
                ],
                vec![abc(Op::GetItem, R0, R2, R3)],
                N,
                false,
            );
        }
        Op::SetItem => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::LoadInt, R1, 7),
                    abc(Op::BuildList, R0, R1, 1),
                    wide(Op::LoadInt, R2, 0),
                ],
                vec![abc(Op::SetItem, R0, R2, R1)],
                N,
                false,
            );
        }
        Op::DeleteItem => {
            assert_constant_stack(
                &label,
                vec![
                    abc(Op::BuildDict, R0, R1, 0),
                    wide(Op::LoadInt, R1, 1),
                    wide(Op::LoadInt, R2, 2),
                ],
                vec![abc(Op::DictSet, R0, R1, R2), abc(Op::DeleteItem, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::GetAttr => {
            let mut setup = make_class(R1, FN_CLASS_RICH, R3);
            setup.extend([wide(Op::LoadInt, R2, 9), abc(Op::Call, R1, R1, 1)]);
            assert_constant_stack(&label, setup, vec![abc(Op::GetAttr, R0, R1, S_X)], N, false);
        }
        Op::SetAttr => {
            let mut setup = make_class(R0, FN_CLASS_RICH, R3);
            setup.extend([wide(Op::LoadInt, R1, 9), abc(Op::Call, R0, R0, 1)]);
            assert_constant_stack(&label, setup, vec![abc(Op::SetAttr, R0, R1, S_X)], N, false);
        }
        Op::DeleteAttr => {
            let mut setup = make_class(R0, FN_CLASS_PLAIN, R3);
            setup.extend([abc(Op::Call, R0, R0, 0), wide(Op::LoadInt, R1, 1)]);
            assert_constant_stack(
                &label,
                setup,
                vec![
                    abc(Op::SetAttr, R0, R1, S_X),
                    wide(Op::DeleteAttr, R0, N_X as i32),
                ],
                N,
                false,
            );
        }
        Op::LoadMethod | Op::CallMethod => {
            let mut setup = make_class(R1, FN_CLASS_RICH, R4);
            setup.extend([
                wide(Op::LoadInt, R2, 9),
                abc(Op::Call, R1, R1, 1),
                wide(Op::LoadInt, R5, 3),
            ]);
            assert_constant_stack(
                &label,
                setup,
                vec![
                    abc(Op::LoadMethod, R3, R1, S_M),
                    abc(Op::CallMethod, R0, R3, 1),
                ],
                N,
                false,
            );
        }
        Op::CallKeywords => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R1, FN_KW),
                    wide(Op::LoadInt, R2, 1),
                    wide(Op::LoadInt, R3, 2),
                ],
                vec![
                    abc(Op::CallKeywords, R0, R1, 2),
                    wide(Op::KeywordNames, 0, C_KW_TUPLE_B),
                ],
                N,
                false,
            );
        }
        Op::KeywordNames => {
            // `verify` requires `CallKeywords` immediately before `KeywordNames` and
            // forbids jumping to `KeywordNames`, so it only appears paired with
            // `CallKeywords`.
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R1, FN_KW),
                    wide(Op::LoadInt, R2, 1),
                    wide(Op::LoadInt, R3, 2),
                ],
                vec![
                    abc(Op::CallKeywords, R0, R1, 2),
                    wide(Op::KeywordNames, 0, C_KW_TUPLE_B),
                ],
                N,
                false,
            );
        }
        Op::CallSpread => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R1, FN_PLAIN),
                    wide(Op::LoadConst, R2, C_TUPLE_ONE),
                ],
                vec![abc(Op::CallSpread, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::SetDefaults => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R0, FN_PLAIN),
                    wide(Op::LoadConst, R1, C_TUPLE_ONE),
                ],
                vec![abc(Op::SetDefaults, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::SetKeywordDefaults => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R0, FN_KW),
                    wide(Op::LoadConst, R2, C_KEY_B),
                    wide(Op::LoadInt, R3, 1),
                    abc(Op::BuildDict, R1, R2, 1),
                ],
                vec![abc(Op::SetKeywordDefaults, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::SetAnnotations => {
            assert_constant_stack(
                &label,
                vec![
                    wide(Op::MakeFunction, R0, FN_PLAIN),
                    abc(Op::BuildDict, R1, R2, 0),
                ],
                vec![abc(Op::SetAnnotations, R0, R1, 0)],
                N,
                false,
            );
        }
        Op::SetClosure => {
            assert_constant_stack(
                &label,
                vec![wide(Op::LoadInt, R1, 7), abc(Op::MakeCell, R1, 1, 0)],
                vec![
                    wide(Op::MakeFunction, R0, FN_CLOSURE),
                    abc(Op::SetClosure, R0, R1, 1),
                ],
                N,
                false,
            );
        }
        Op::MakeClass => {
            assert_constant_stack(
                &label,
                vec![],
                make_class(R0, FN_CLASS_EMPTY, R1),
                if cfg!(miri) { 2 } else { 40 },
                false,
            );
        }
        Op::LoadNamespace | Op::StoreNamespace | Op::DeleteNamespace => {
            // `FN_CLASS_NS_LOOP` runs `print(1)`, 200 iterations of all three namespace
            // ops, and `print(2)` inside a live class body.
            let mut code = make_class(R0, FN_CLASS_NS_LOOP, R1);
            code.push(wide(Op::LoadSpecial, R0, NONE));
            code.push(abc(Op::Return, R0, 0, 0));
            let program = build_program(code);
            assert_program_constant_stack(&label, &program, false);
        }
        Op::BindSpecial => {
            let mut setup = make_class(R1, FN_CLASS_RICH, R3);
            setup.extend([wide(Op::LoadInt, R2, 9), abc(Op::Call, R1, R1, 1)]);
            assert_constant_stack(&label, setup, vec![abc(op, R0, R1, 0)], N, false);
        }
        Op::Import
        | Op::ImportFrom
        | Op::Raise
        | Op::Reraise
        | Op::CheckExc
        | Op::PopExc
        | Op::PushNoExc
        | Op::ExcInfo => {
            // Exercise both an explicit raise and the ordinary failure path.
            let mut code = print_marker(1).to_vec();
            code.push(wide(Op::LoadGlobal, R0, 1));
            code.push(wide(Op::LoadInt, R_I, N));
            code.push(wide(Op::LoadInt, R_ONE, 1));
            let start = code.len() as u32;
            code.extend([
                match op {
                    Op::Raise => abc(Op::Raise, R0, 1, 0),
                    Op::Import => wide(Op::Import, R1, 0),
                    Op::ImportFrom => abc(Op::ImportFrom, R1, R0, R0),
                    _ => abc(Op::RaiseAssertion, 0, 0, 0),
                },
                // Only an exception can enter Reraise. A successful import would
                // return before the second stack probe and fail the test.
                abc(Op::Return, R0, 0, 0),
                abc(Op::Reraise, 0, 0, 0),
                abc(Op::ExcInfo, R1, R1, 0),
                abc(Op::CheckExc, R1, R2, R0),
                abc(Op::PopExc, 0, 0, 0),
                abc(Op::PushNoExc, 0, 0, 0),
                abc(Op::PopExc, 0, 0, 0),
                abc(Op::Sub, R_I, R_I, R_ONE),
                wide(Op::JumpIfTrue, R_I, -10),
            ]);
            code.extend(print_marker(2));
            code.push(abc(Op::Return, R0, 0, 0));
            let mut main = module(MODULE_REGS, code);
            for (index, target) in [(start, start + 2), (start + 2, start + 3)] {
                main.handlers.push(kringel_bytecode::ExceptionHandler {
                    start: index,
                    end: index + 1,
                    target,
                    exc: R1,
                    keep: 0,
                });
            }
            let program = programs::program_with_names(
                &["print", "Exception"],
                &["missing"],
                vec![],
                vec![main],
            );
            assert_program_constant_stack(&label, &program, false);
        }
        Op::Yield | Op::Delegate | Op::Send => {
            let mut main = print_marker(1).to_vec();
            main.extend([
                wide(Op::MakeFunction, R1, 1),
                abc(Op::Call, R1, R1, 0),
                abc(Op::ForIter, R0, R1, 0),
                wide(Op::Jump, 0, 1),
                wide(Op::Jump, 0, -3),
            ]);
            main.extend(print_marker(2));
            main.push(abc(Op::Return, R0, 0, 0));
            let mut g = programs::function(
                "g",
                0,
                &[],
                2,
                vec![
                    wide(Op::LoadInt, 0, N),
                    wide(Op::LoadInt, 1, 1),
                    abc(Op::Yield, 0, 1, 0),
                    wide(Op::LoadInt, 1, 1),
                    abc(Op::Sub, 0, 0, 1),
                    wide(Op::JumpIfTrue, 0, -4),
                    abc(Op::Return, 0, 0, 0),
                ],
            );
            g.kind = kringel_bytecode::FunctionKind::Generator;
            let mut functions = vec![module(MODULE_REGS, main)];
            if op != Op::Yield {
                let mut parent = programs::function(
                    "parent",
                    0,
                    &[],
                    3,
                    vec![
                        wide(Op::MakeFunction, 0, 2),
                        abc(Op::Call, 0, 0, 0),
                        abc(Op::Delegate, 0, 0, 0),
                        wide(Op::LoadSpecial, 1, NONE),
                        abc(Op::Send, 2, 0, 1),
                        wide(Op::Jump, 0, 2),
                        abc(Op::Yield, 2, 1, 0),
                        wide(Op::Jump, 0, -4),
                        abc(Op::Return, 2, 0, 0),
                    ],
                );
                parent.kind = kringel_bytecode::FunctionKind::Generator;
                functions.push(parent);
            }
            functions.push(g);
            let program = programs::program(GLOBALS, vec![], functions);
            assert_program_constant_stack(&label, &program, false);
        }
        Op::RaiseAssertion => {
            // With no handler the assertion escapes the program.
            let program = build_program(vec![
                wide(Op::LoadConst, R0, C_HI),
                abc(Op::RaiseAssertion, R0, 1, 0),
                abc(Op::Return, R0, 0, 0),
            ]);
            let mut engine = Engine::builder().output(StackProbe::default()).build();
            match engine.run(&program) {
                Err(RunError::Python(err)) => assert_eq!(err.kind, Some(ErrorKind::AssertionError)),
                other => panic!("expected AssertionError, got {other:?}"),
            }
        }
    }
}

/// Exercises slow binary arithmetic exit paths (floats, big ints, strings).
#[test]
fn exit_paths_binary_slow() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };

    // 1. Binary arithmetic slow paths: floats, big ints, str + str (normal and in-place).
    for (name, op) in [
        ("Add float", Op::Add),
        ("Sub float", Op::Sub),
        ("Mul float", Op::Mul),
        ("FloorDiv float", Op::FloorDiv),
        ("Mod float", Op::Mod),
        ("TrueDiv float", Op::TrueDiv),
        ("InPlaceAdd float", Op::InPlaceAdd),
    ] {
        assert_constant_stack(
            name,
            vec![wide(Op::LoadConst, R1, C_F1), wide(Op::LoadConst, R2, C_F2)],
            vec![abc(op, R0, R1, R2)],
            N,
            false,
        );
    }
    for (name, op) in [
        ("Add bigint", Op::Add),
        ("InPlaceAdd bigint", Op::InPlaceAdd),
        ("Pow bigint", Op::Pow),
    ] {
        assert_constant_stack(
            name,
            vec![wide(Op::LoadConst, R1, C_BIG), wide(Op::LoadInt, R2, 2)],
            vec![abc(op, R0, R1, R2)],
            N,
            false,
        );
    }
    for (name, op) in [("Add str", Op::Add), ("InPlaceAdd str", Op::InPlaceAdd)] {
        assert_constant_stack(
            name,
            vec![wide(Op::LoadConst, R1, C_HI), wide(Op::LoadConst, R2, C_LO)],
            vec![abc(op, R0, R1, R2)],
            N,
            false,
        );
    }
}

/// Exercises slow comparison, unary, branch, and interrupt exit paths.
#[test]
fn exit_paths_comparisons_branches_and_interrupts() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };

    // 2. Comparison slow paths: floats and strings.
    for (name, op) in [
        ("Eq float", Op::Eq),
        ("Ne float", Op::Ne),
        ("Lt float", Op::Lt),
        ("Le float", Op::Le),
        ("Gt float", Op::Gt),
        ("Ge float", Op::Ge),
    ] {
        assert_constant_stack(
            name,
            vec![wide(Op::LoadConst, R1, C_F1), wide(Op::LoadConst, R2, C_F2)],
            vec![abc(op, R0, R1, R2)],
            N,
            false,
        );
    }
    assert_constant_stack(
        "Lt str",
        vec![wide(Op::LoadConst, R1, C_HI), wide(Op::LoadConst, R2, C_LO)],
        vec![abc(Op::Lt, R0, R1, R2)],
        N,
        false,
    );

    // 3. Unary and branch slow paths (`op_other` truthiness and float negation).
    assert_constant_stack(
        "Neg float",
        vec![wide(Op::LoadConst, R1, C_F1)],
        vec![abc(Op::Neg, R0, R1, 0)],
        N,
        false,
    );
    assert_constant_stack(
        "Not slow int",
        vec![wide(Op::LoadInt, R1, 5)],
        vec![abc(Op::Not, R0, R1, 0)],
        N,
        false,
    );
    assert_constant_stack(
        "JumpIfFalse slow truthy & falsy",
        vec![wide(Op::LoadInt, R1, 5), wide(Op::LoadInt, R2, 0)],
        vec![
            wide(Op::JumpIfFalse, R1, 0),
            wide(Op::JumpIfFalse, R2, 0),
            wide(Op::JumpIfTrue, R1, 0),
            wide(Op::JumpIfTrue, R2, 0),
        ],
        N,
        false,
    );
    assert_constant_stack(
        "JumpIfSet unset fallthrough",
        vec![],
        vec![wide(Op::JumpIfSet, R10, 0)],
        N,
        false,
    );

    // 4. Interrupt handler (`op_interrupt`) on backward jump and calls via `collect_always`.
    assert_constant_stack(
        "op_interrupt on jump and call",
        vec![
            wide(Op::MakeFunction, R1, FN_PLAIN),
            wide(Op::LoadInt, R2, 1),
        ],
        vec![abc(Op::Call, R0, R1, 1)],
        if cfg!(miri) { 2 } else { 40 },
        true,
    );
}

/// Exercises plain call growth, native calls, `len`/`str` fast paths, and class calls.
#[test]
fn exit_paths_calls_and_classes() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };

    // 5. Call paths: stack growth, frames capacity growth, native direct, native fallback,
    //    `str(int)` fast path, class with `__init__` (`op_return_init`), class without `__init__`,
    //    class with custom `__new__`, class with non-plain `__init__`, callable instance.
    assert_constant_stack(
        "Call plain grow_stack",
        vec![
            wide(Op::MakeFunction, R1, FN_LARGE),
            wide(Op::LoadInt, R2, 7),
        ],
        vec![abc(Op::Call, R0, R1, 1)],
        if cfg!(miri) { 2 } else { 20 },
        false,
    );
    assert_constant_stack(
        "Call plain grow frames vec",
        vec![
            wide(Op::MakeFunction, R1, FN_RECURSE),
            wide(Op::StoreGlobal, R1, G_VAR),
            wide(Op::LoadInt, R2, if cfg!(miri) { 10 } else { 40 }),
        ],
        vec![abc(Op::Call, R0, R1, 1)],
        if cfg!(miri) { 2 } else { 20 },
        false,
    );
    assert_constant_stack(
        "Call len fast paths (str, list, tuple, dict) and native direct fallback (set)",
        vec![
            wide(Op::LoadGlobal, R1, G_LEN),
            wide(Op::LoadConst, R3, C_HI),
            wide(Op::LoadInt, R7, 1),
            abc(Op::BuildList, R4, R7, 1),
            abc(Op::BuildTuple, R5, R7, 1),
            abc(Op::BuildDict, R6, R7, 0),
            abc(Op::BuildSet, R8, R7, 1),
        ],
        vec![
            abc(Op::Move, R2, R3, 0),
            abc(Op::Call, R0, R1, 1),
            abc(Op::Move, R2, R4, 0),
            abc(Op::Call, R0, R1, 1),
            abc(Op::Move, R2, R5, 0),
            abc(Op::Call, R0, R1, 1),
            abc(Op::Move, R2, R6, 0),
            abc(Op::Call, R0, R1, 1),
            abc(Op::Move, R2, R8, 0),
            abc(Op::Call, R0, R1, 1),
        ],
        N,
        false,
    );
    assert_constant_stack(
        "Call native call_built_in fallback (int())",
        vec![wide(Op::LoadGlobal, R1, G_INT)],
        vec![abc(Op::Call, R0, R1, 0)],
        N,
        false,
    );
    assert_constant_stack(
        "Call str(small_int) fast path",
        vec![wide(Op::LoadGlobal, R1, G_STR), wide(Op::LoadInt, R2, 123)],
        vec![abc(Op::Call, R0, R1, 1)],
        N,
        false,
    );
    {
        let mut setup = make_class(R1, FN_CLASS_RICH, R4);
        setup.push(wide(Op::LoadInt, R3, 10));
        assert_constant_stack(
            "Call class with plain __init__ and op_return_init",
            setup,
            vec![abc(Op::Move, R2, R1, 0), abc(Op::Call, R0, R2, 1)],
            N,
            false,
        );
    }
    {
        let setup = make_class(R1, FN_CLASS_PLAIN, R4);
        assert_constant_stack(
            "Call class without __init__",
            setup,
            vec![abc(Op::Move, R2, R1, 0), abc(Op::Call, R0, R2, 0)],
            N,
            false,
        );
    }
    {
        let setup = make_class(R1, FN_CLASS_CUSTOM_NEW, R4);
        assert_constant_stack(
            "Call class with custom __new__",
            setup,
            vec![abc(Op::Move, R2, R1, 0), abc(Op::Call, R0, R2, 0)],
            N,
            false,
        );
    }
    {
        let setup = make_class(R1, FN_CLASS_NONPLAIN_INIT, R4);
        assert_constant_stack(
            "Call class with non-plain __init__",
            setup,
            vec![abc(Op::Move, R2, R1, 0), abc(Op::Call, R0, R2, 0)],
            N,
            false,
        );
    }
    {
        let mut setup = make_class(R1, FN_CLASS_RICH, R3);
        setup.extend([
            wide(Op::LoadInt, R2, 1),
            abc(Op::Call, R1, R1, 1),
            wide(Op::LoadInt, R2, 5),
        ]);
        assert_constant_stack(
            "Call callable instance (__call__)",
            setup,
            vec![abc(Op::Call, R0, R1, 1)],
            N,
            false,
        );
    }
}

/// Exercises `CallMethod`, `CallKeywords`, and `CallSpread` exit paths.
#[test]
fn exit_paths_methods_and_keywords() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };

    // 6. CallMethod paths: list.append (fast + grow), dict.get (2-arg hit/miss, 3-arg, slow),
    //    other native method (`str.upper`), non-method function and class attributes.
    assert_constant_stack(
        "CallMethod list.append fast and slow",
        vec![abc(Op::BuildList, R1, R2, 0), wide(Op::LoadInt, R4, 1)],
        vec![
            abc(Op::LoadMethod, R2, R1, S_APPEND),
            abc(Op::CallMethod, R0, R2, 1),
        ],
        N,
        false,
    );
    assert_constant_stack(
        "CallMethod dict.get fast hit, miss, 3-arg, and slow float key",
        vec![
            wide(Op::LoadInt, R10, 1),
            wide(Op::LoadInt, R11, 2),
            abc(Op::BuildDict, R1, R10, 1),
            wide(Op::LoadInt, R4, 1),
            wide(Op::LoadInt, R5, 99),
            wide(Op::LoadConst, R8, C_F1),
        ],
        vec![
            // hit (2 args)
            abc(Op::LoadMethod, R2, R1, S_GET),
            abc(Op::CallMethod, R0, R2, 1),
            // miss (3 args)
            abc(Op::LoadMethod, R2, R1, S_GET),
            abc(Op::CallMethod, R0, R2, 2),
            // slow key (float -> Found::Unknown)
            abc(Op::LoadMethod, R6, R1, S_GET),
            abc(Op::CallMethod, R0, R6, 1),
        ],
        N,
        false,
    );
    assert_constant_stack(
        "CallMethod str.upper",
        vec![wide(Op::LoadConst, R1, C_HI)],
        vec![
            abc(Op::LoadMethod, R2, R1, S_UPPER),
            abc(Op::CallMethod, R0, R2, 0),
        ],
        N,
        false,
    );
    {
        let mut setup = make_class(R1, FN_CLASS_PLAIN, R6);
        setup.extend(make_class(R2, FN_CLASS_RICH, R6));
        setup.extend([
            abc(Op::Call, R1, R1, 0),
            wide(Op::MakeFunction, R3, FN_PLAIN),
            abc(Op::SetAttr, R1, R3, S_FN_ATTR),
            abc(Op::SetAttr, R1, R2, S_CLS_ATTR),
            wide(Op::LoadInt, R6, 7),
        ]);
        assert_constant_stack(
            "CallMethod non-method function and class attributes",
            setup,
            vec![
                // obj.fn_attr(7)
                abc(Op::LoadMethod, R4, R1, S_FN_ATTR),
                abc(Op::CallMethod, R0, R4, 1),
                // obj.cls_attr(7) -> class with __init__ through LoadMethod!
                abc(Op::LoadMethod, R4, R1, S_CLS_ATTR),
                abc(Op::CallMethod, R0, R4, 1),
            ],
            N,
            false,
        );
    }

    // 7. CallKeywords native + CallSpread with kwargs dict.
    assert_constant_stack(
        "CallKeywords native (sorted with reverse=True)",
        vec![
            wide(Op::LoadGlobal, R1, G_SORTED),
            wide(Op::LoadInt, R5, 1),
            abc(Op::BuildList, R2, R5, 1),
            wide(Op::LoadSpecial, R3, TRUE),
        ],
        vec![
            abc(Op::CallKeywords, R0, R1, 2),
            wide(Op::KeywordNames, 0, C_KW_TUPLE_REVERSE),
        ],
        N,
        false,
    );
    assert_constant_stack(
        "CallSpread with kwargs dict",
        vec![
            wide(Op::MakeFunction, R1, FN_KW),
            wide(Op::LoadInt, R5, 1),
            abc(Op::BuildTuple, R2, R5, 1),
            wide(Op::LoadConst, R6, C_KEY_B),
            wide(Op::LoadInt, R7, 2),
            abc(Op::BuildDict, R3, R6, 1),
        ],
        vec![abc(Op::CallSpread, R0, R1, 1)],
        N,
        false,
    );
}

/// Exercises `ForIter`, `GetItem`/`SetItem`, `GetAttr`/`SetAttr`, and `ListAppend` exit paths.
#[test]
fn exit_paths_iterators_items_and_attributes() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };

    // 8. ForIter paths: list, tuple, exhausted, custom __next__.
    assert_constant_stack(
        "ForIter list, tuple, and exhausted",
        vec![
            wide(Op::LoadInt, R4, 1),
            abc(Op::BuildList, R1, R4, 1),
            abc(Op::BuildTuple, R2, R4, 1),
        ],
        vec![
            abc(Op::GetIter, R3, R1, 0),
            abc(Op::ForIter, R0, R3, 0),
            wide(Op::Jump, 0, 1),
            abc(Op::ForIter, R0, R3, 0),
            wide(Op::Jump, 0, 0),
            abc(Op::GetIter, R3, R2, 0),
            abc(Op::ForIter, R0, R3, 0),
            wide(Op::Jump, 0, 1),
            abc(Op::ForIter, R0, R3, 0),
            wide(Op::Jump, 0, 0),
        ],
        N,
        false,
    );
    {
        let mut setup = make_class(R1, FN_CLASS_RICH, R3);
        setup.extend([wide(Op::LoadInt, R2, 1), abc(Op::Call, R1, R1, 1)]);
        assert_constant_stack(
            "ForIter custom __next__",
            setup,
            vec![abc(Op::ForIter, R0, R1, 0), wide(Op::Jump, 0, 0)],
            N,
            false,
        );
    }

    // 9. GetItem / SetItem slow paths: tuple, dict (existing + new + grow), custom __getitem__/__setitem__.
    assert_constant_stack(
        "GetItem tuple and dict; SetItem dict update and grow",
        vec![
            wide(Op::LoadInt, R1, 7),
            abc(Op::BuildTuple, R2, R1, 1),
            abc(Op::BuildDict, R3, R1, 0),
            wide(Op::LoadInt, R4, 0),
        ],
        vec![
            abc(Op::GetItem, R0, R2, R4),
            abc(Op::SetItem, R3, R_I, R1),
            abc(Op::GetItem, R0, R3, R_I),
        ],
        N,
        false,
    );
    {
        let mut setup = make_class(R1, FN_CLASS_RICH, R3);
        setup.extend([wide(Op::LoadInt, R2, 1), abc(Op::Call, R1, R1, 1)]);
        assert_constant_stack(
            "GetItem and SetItem custom __getitem__/__setitem__",
            setup,
            vec![abc(Op::GetItem, R0, R1, R2), abc(Op::SetItem, R1, R2, R2)],
            N,
            false,
        );
    }

    // 10. GetAttr / SetAttr paths: InlineAddition, overflow Place (5th attr), ClassValue,
    //     property get/set, custom __getattr__/__setattr__.
    {
        let mut setup = make_class(R1, FN_CLASS_PLAIN, R6);
        setup.extend(make_class(R2, FN_CLASS_RICH, R6));
        setup.extend(make_class(R3, FN_CLASS_DYNAMIC, R6));
        setup.extend([
            wide(Op::LoadInt, R5, 1),
            abc(Op::Call, R2, R2, 1), // rich instance
            abc(Op::Call, R3, R3, 0), // dynamic instance
            // Give a plain instance 5 attributes so `e` lives in overflow (`CacheKind::Place`).
            abc(Op::Call, R4, R1, 0),
            abc(Op::SetAttr, R4, R5, S_A),
            abc(Op::SetAttr, R4, R5, S_B),
            abc(Op::SetAttr, R4, R5, S_C),
            abc(Op::SetAttr, R4, R5, S_D),
            abc(Op::SetAttr, R4, R5, S_E),
        ]);
        assert_constant_stack(
            "GetAttr and SetAttr all cache and slow paths",
            setup,
            vec![
                // InlineAddition on fresh plain instance
                abc(Op::Move, R8, R1, 0),
                abc(Op::Call, R7, R8, 0),
                abc(Op::SetAttr, R7, R5, S_X),
                abc(Op::SetAttr, R7, R5, S_Y),
                // Overflow Place read + write
                abc(Op::GetAttr, R0, R4, S_E),
                abc(Op::SetAttr, R4, R5, S_E),
                // ClassValue read
                abc(Op::GetAttr, R0, R2, S_CLS_VAL),
                // Property get + set
                abc(Op::GetAttr, R0, R2, S_PROP),
                abc(Op::SetAttr, R2, R5, S_PROP),
                // Custom __getattr__ + __setattr__
                abc(Op::GetAttr, R0, R3, S_X),
                abc(Op::SetAttr, R3, R5, S_X),
            ],
            N,
            false,
        );
    }

    // 11. ListAppend fast path, growth fallback, and list-subclass fallback.
    assert_constant_stack(
        "ListAppend fast and slow growth",
        vec![abc(Op::BuildList, R1, R2, 0), wide(Op::LoadInt, R2, 1)],
        vec![abc(Op::ListAppend, R1, R2, 0)],
        if cfg!(miri) { 10 } else { 200 },
        false,
    );
    assert_constant_stack(
        "ListAppend list subclass fallback",
        vec![
            wide(Op::MakeFunction, R3, FN_CLASS_EMPTY),
            wide(Op::LoadConst, R4, C_CLASS_NAME),
            wide(Op::LoadGlobal, R6, G_LIST),
            abc(Op::BuildTuple, R5, R6, 1),
            abc(Op::MakeClass, R1, R3, 0),
            abc(Op::Call, R1, R1, 0),
            wide(Op::LoadInt, R2, 1),
        ],
        vec![abc(Op::ListAppend, R1, R2, 0)],
        if cfg!(miri) { 4 } else { 50 },
        false,
    );
}

/// Verifies `Op::ListAppend` on both its fast `push_to_list` path and its `append_to_list`
/// fallbacks: exact list capacity growth, a `list` subclass, a non-list target, and an unset
/// item register.
#[test]
fn list_append_fast_and_fallback_paths() {
    let rounds = if cfg!(miri) { 20 } else { 200 };
    // 1. Exact list crossing capacity growths (fast path + growth fallback) and verifying items.
    let mut code = vec![
        abc(Op::BuildList, R0, R1, 0),
        wide(Op::LoadInt, R_I, 0),
        wide(Op::LoadInt, R_LIMIT, rounds),
        wide(Op::LoadInt, R_ONE, 1),
    ];
    let loop_start = code.len();
    code.extend([
        abc(Op::ListAppend, R0, R_I, 0),
        abc(Op::Add, R_I, R_I, R_ONE),
        abc(Op::Lt, R_COND, R_I, R_LIMIT),
    ]);
    let back = -((code.len() - loop_start + 1) as i32);
    code.extend([
        wide(Op::JumpIfTrue, R_COND, back),
        // Print `len(xs)`, `xs[0]`, `xs[rounds - 1]`.
        wide(Op::LoadGlobal, R1, G_LEN),
        abc(Op::Move, R2, R0, 0),
        abc(Op::Call, R3, R1, 1),
        wide(Op::LoadInt, R4, 0),
        abc(Op::GetItem, R4, R0, R4),
        wide(Op::LoadInt, R5, rounds - 1),
        abc(Op::GetItem, R5, R0, R5),
        wide(Op::LoadGlobal, R2, G_PRINT),
        abc(Op::Call, R2, R2, 3),
        // 2. `list` subclass leaves `push_to_list` and appends via `append_to_list`.
        wide(Op::MakeFunction, R6, FN_CLASS_EMPTY),
        wide(Op::LoadConst, R7, C_CLASS_NAME),
        wide(Op::LoadGlobal, R9, G_LIST),
        abc(Op::BuildTuple, R8, R9, 1),
        abc(Op::MakeClass, R6, R6, 0),
        abc(Op::Call, R6, R6, 0),
        wide(Op::LoadInt, R7, 10),
        abc(Op::ListAppend, R6, R7, 0),
        wide(Op::LoadInt, R7, 20),
        abc(Op::ListAppend, R6, R7, 0),
        wide(Op::LoadGlobal, R5, G_PRINT),
        abc(Op::Call, R5, R5, 1),
        wide(Op::LoadSpecial, R0, NONE),
        abc(Op::Return, R0, 0, 0),
    ]);
    let output = Output::default();
    let mut engine = Engine::builder().output(output.clone()).build();
    assert_eq!(engine.run(&build_program(code)), Ok(()));
    assert_eq!(
        output.take(),
        format!("{rounds} 0 {}\n[10, 20]\n", rounds - 1)
    );

    // 3. Non-list target raises `TypeError` through `append_to_list`.
    let non_list = build_program(vec![
        wide(Op::LoadInt, R0, 1),
        wide(Op::LoadInt, R1, 2),
        abc(Op::ListAppend, R0, R1, 0),
        abc(Op::Return, R0, 0, 0),
    ]);
    match engine.run(&non_list) {
        Err(RunError::Python(err)) => assert_eq!(err.kind, Some(ErrorKind::TypeError)),
        other => panic!("expected TypeError for ListAppend on int, got {other:?}"),
    }

    // 4. Unset item register raises `TypeError` through `append_to_list`.
    let unset_item = build_program(vec![
        abc(Op::BuildList, R0, R1, 0),
        abc(Op::ListAppend, R0, R1, 0),
        abc(Op::Return, R0, 0, 0),
    ]);
    match engine.run(&unset_item) {
        Err(RunError::Python(err)) => {
            assert_eq!(err.kind, Some(ErrorKind::TypeError));
            assert!(err.message.contains("unset"), "{err:?}");
        }
        other => panic!("expected TypeError for ListAppend with unset item, got {other:?}"),
    }
}

/// Runs 100,000 iterations of a mixed workload on a small 256 KiB thread stack.
#[test]
fn hundred_thousand_iterations_on_small_stack() {
    let iterations = if cfg!(miri) { 20 } else { 100_000 };
    let handle = thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut setup = make_class(R1, FN_CLASS_RICH, R9);
            setup.extend([
                wide(Op::LoadInt, R2, 1),
                abc(Op::Call, R1, R1, 1), // rich instance
                wide(Op::MakeFunction, R3, FN_PLAIN),
                wide(Op::LoadConst, R5, C_HI),
                wide(Op::LoadConst, R6, C_LO),
                wide(Op::LoadGlobal, R7, G_LEN),
                wide(Op::LoadInt, R9, 3),
                wide(Op::LoadInt, R12, 9),
            ]);
            setup.extend(make_class(R13, FN_CLASS_RICH, R15));
            setup.push(wide(Op::LoadInt, R15, 5));
            let body = vec![
                // Plain function call
                abc(Op::Move, R4, R_I, 0),
                abc(Op::Call, R0, R3, 1),
                // Method call on rich instance (`R10 = fn`, `R11 = self`, `R12 = arg`)
                abc(Op::LoadMethod, R10, R1, S_M),
                abc(Op::CallMethod, R0, R10, 1),
                // Attribute read/write
                abc(Op::GetAttr, R0, R1, S_X),
                abc(Op::SetAttr, R1, R_I, S_X),
                // Native call (`len(hi)` at `R7`, arg at `R8`)
                abc(Op::Move, R8, R5, 0),
                abc(Op::Call, R0, R7, 1),
                // Slow binary (`str + str`), `op_other` (`Xor`), `op_build` (`BuildTuple`)
                abc(Op::Add, R0, R5, R6),
                abc(Op::Xor, R0, R_I, R9),
                abc(Op::BuildTuple, R0, R5, 2),
                // Class instantiation + `__init__` + `op_return_init` (reload callee `R14` from `R13`)
                abc(Op::Move, R14, R13, 0),
                abc(Op::Call, R0, R14, 1),
            ];
            assert_constant_stack(
                "100k mixed loop on 256 KiB stack",
                setup,
                body,
                iterations,
                false,
            );
        })
        .unwrap();
    handle.join().unwrap();
}

/// Exercises the exit paths of cached attributes: `TypeClassValue`, `@property` direct frame push (plain and closure
/// getters and setters, with and without `collect_always`), class/instance `LoadMethod` caches,
/// and direct non-plain `Function` / `BoundMethod` calls in `op_call_other`.
#[test]
fn exit_paths_s4_class_property_and_calls() {
    const N: i32 = if cfg!(miri) { 2 } else { 150 };

    let mut setup = make_class(R1, FN_CLASS_WITH_PROPERTY, R8);
    setup.extend(make_class(R2, FN_CLASS_PLAIN, R8));
    setup.extend([
        // Cached.cls_attr = Plain (constructor via TypeClassValue)
        abc(Op::SetAttr, R1, R2, S_CLS_ATTR),
        // R3 = Cached()
        abc(Op::Move, R8, R1, 0),
        abc(Op::Call, R3, R8, 0),
        // R3.fn_attr = plain (own inline callable via LoadMethod)
        wide(Op::MakeFunction, R4, FN_PLAIN),
        abc(Op::SetAttr, R3, R4, S_FN_ATTR),
        // R5 = closure()
        wide(Op::LoadInt, R8, 11),
        abc(Op::MakeCell, R8, 1, 0),
        wide(Op::MakeFunction, R5, FN_CLOSURE),
        abc(Op::SetClosure, R5, R8, 1),
        // R6 = fn_with_default(a, b=1)
        wide(Op::MakeFunction, R6, FN_KW),
        wide(Op::LoadInt, R8, 1),
        abc(Op::BuildTuple, R9, R8, 1),
        abc(Op::SetDefaults, R6, R9, 0),
        // R7 = bound method R3.m
        abc(Op::GetAttr, R7, R3, S_M),
        // R12 = 7 (argument)
        wide(Op::LoadInt, R12, 7),
    ]);
    let body = vec![
        // TypeClassValue (`Cached.cls_val`) and ClassValue (`Cached().cls_val`)
        abc(Op::GetAttr, R0, R1, S_CLS_VAL),
        abc(Op::GetAttr, R0, R3, S_CLS_VAL),
        // Plain @property getter & setter (`FrameKind::Call` and `FrameKind::Discard`)
        abc(Op::GetAttr, R0, R3, S_PROP),
        abc(Op::SetAttr, R3, R12, S_PROP),
        // Closure @property getter & setter (`begin_property_call`)
        abc(Op::GetAttr, R0, R3, S_PROP_CL),
        abc(Op::SetAttr, R3, R12, S_PROP_CL),
        // Class LoadMethod: staticmethod, classmethod, unbound method, constructor, mro()
        abc(Op::LoadMethod, R10, R1, S_SM),
        abc(Op::CallMethod, R0, R10, 1),
        abc(Op::LoadMethod, R10, R1, S_CM),
        abc(Op::CallMethod, R0, R10, 1),
        abc(Op::LoadMethod, R10, R1, S_M),
        abc(Op::Move, R13, R12, 0),
        abc(Op::Move, R12, R3, 0),
        abc(Op::CallMethod, R0, R10, 2),
        abc(Op::Move, R12, R13, 0),
        abc(Op::LoadMethod, R10, R1, S_CLS_ATTR),
        abc(Op::CallMethod, R0, R10, 0),
        abc(Op::LoadMethod, R10, R1, S_MRO),
        abc(Op::CallMethod, R0, R10, 0),
        // Instance LoadMethod: staticmethod, classmethod, own inline callable
        abc(Op::LoadMethod, R10, R3, S_SM),
        abc(Op::CallMethod, R0, R10, 1),
        abc(Op::LoadMethod, R10, R3, S_CM),
        abc(Op::CallMethod, R0, R10, 1),
        abc(Op::LoadMethod, R10, R3, S_FN_ATTR),
        abc(Op::CallMethod, R0, R10, 1),
        // Direct op_call_other: closure, defaults, bound method
        abc(Op::Move, R10, R5, 0),
        abc(Op::Call, R0, R10, 0),
        abc(Op::Move, R10, R6, 0),
        abc(Op::Move, R11, R12, 0),
        abc(Op::Call, R0, R10, 1),
        abc(Op::Move, R10, R7, 0),
        abc(Op::Move, R11, R12, 0),
        abc(Op::Call, R0, R10, 1),
    ];
    assert_constant_stack(
        "class, property and call caches",
        setup.clone(),
        body.clone(),
        N,
        false,
    );
    assert_constant_stack(
        "class, property and call caches (collect_always)",
        setup,
        body,
        if cfg!(miri) { 2 } else { 20 },
        true,
    );
}

/// Verifies tracebacks, recursion limits, and stop requests on direct-frame `@property` calls.
#[test]
fn property_direct_frame_tracebacks_recursion_and_stop() {
    struct StopOnWrite(Arc<Mutex<Option<kringel_vm::StopHandle>>>);
    impl Write for StopOnWrite {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let handle = self.0.lock().unwrap().take();
            if let Some(handle) = handle {
                handle.stop();
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    // 1. Getter error traceback includes `<module>` and `prop_get_err` at line 42.
    let mut getter_err = make_class(R1, FN_CLASS_WITH_PROPERTY, R4);
    getter_err.extend([
        abc(Op::Call, R2, R1, 0),
        abc(Op::GetAttr, R0, R2, S_PROP_ERR),
        abc(Op::Return, R0, 0, 0),
    ]);
    let mut engine = Engine::builder().build();
    match engine.run(&build_program(getter_err)) {
        Err(RunError::Python(err)) => {
            assert_eq!(err.kind, Some(ErrorKind::ZeroDivisionError));
            let frames: Vec<_> = err
                .traceback
                .iter()
                .map(|t| (t.function.as_str(), t.line))
                .collect();
            assert_eq!(frames.last(), Some(&("prop_get_err", 42)), "{frames:?}");
            assert_eq!(frames.first().map(|t| t.0), Some("<module>"), "{frames:?}");
        }
        other => panic!("expected ZeroDivisionError from property getter, got {other:?}"),
    }

    // 2. Setter error traceback includes `<module>` and `prop_set_err` at line 43.
    let mut setter_err = make_class(R1, FN_CLASS_WITH_PROPERTY, R4);
    setter_err.extend([
        abc(Op::Call, R2, R1, 0),
        wide(Op::LoadInt, R3, 1),
        abc(Op::SetAttr, R2, R3, S_PROP_ERR),
        abc(Op::Return, R2, 0, 0),
    ]);
    match engine.run(&build_program(setter_err)) {
        Err(RunError::Python(err)) => {
            assert_eq!(err.kind, Some(ErrorKind::ZeroDivisionError));
            let frames: Vec<_> = err
                .traceback
                .iter()
                .map(|t| (t.function.as_str(), t.line))
                .collect();
            assert_eq!(frames.last(), Some(&("prop_set_err", 43)), "{frames:?}");
            assert_eq!(frames.first().map(|t| t.0), Some("<module>"), "{frames:?}");
        }
        other => panic!("expected ZeroDivisionError from property setter, got {other:?}"),
    }

    // 3. Recursive property getter and setter hit RecursionError cleanly.
    let mut rec_engine = Engine::builder().recursion_limit(20).build();
    let mut rec_get = make_class(R1, FN_CLASS_WITH_PROPERTY, R4);
    rec_get.extend([
        abc(Op::Call, R2, R1, 0),
        abc(Op::GetAttr, R0, R2, S_PROP_REC),
        abc(Op::Return, R0, 0, 0),
    ]);
    match rec_engine.run(&build_program(rec_get)) {
        Err(RunError::Python(err)) => assert_eq!(err.kind, Some(ErrorKind::RecursionError)),
        other => panic!("expected RecursionError from recursive getter, got {other:?}"),
    }
    let mut rec_set = make_class(R1, FN_CLASS_WITH_PROPERTY, R4);
    rec_set.extend([
        abc(Op::Call, R2, R1, 0),
        wide(Op::LoadInt, R3, 1),
        abc(Op::SetAttr, R2, R3, S_PROP_REC),
        abc(Op::Return, R2, 0, 0),
    ]);
    match rec_engine.run(&build_program(rec_set)) {
        Err(RunError::Python(err)) => assert_eq!(err.kind, Some(ErrorKind::RecursionError)),
        other => panic!("expected RecursionError from recursive setter, got {other:?}"),
    }

    // 4. A stop request between two reads of a cached property. stopping.rs stops a getter.
    let slot = Arc::new(Mutex::new(None));
    let mut stop_engine = Engine::builder()
        .output(StopOnWrite(Arc::clone(&slot)))
        .build();
    *slot.lock().unwrap() = Some(stop_engine.stop_handle());
    let mut stop_code = make_class(R1, FN_CLASS_WITH_PROPERTY, R4);
    stop_code.extend([
        abc(Op::Call, R2, R1, 0),
        // Warm cache on first property read, then print (triggers stop), then second read.
        abc(Op::GetAttr, R0, R2, S_PROP),
        wide(Op::LoadGlobal, R3, G_PRINT),
        abc(Op::Move, R4, R0, 0),
        abc(Op::Call, R3, R3, 1),
        abc(Op::GetAttr, R0, R2, S_PROP),
        abc(Op::Return, R0, 0, 0),
    ]);
    assert_eq!(
        stop_engine.run(&build_program(stop_code)),
        Err(RunError::Stopped)
    );
}
