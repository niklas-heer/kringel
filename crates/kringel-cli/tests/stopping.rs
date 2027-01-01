//! A request from another thread stops every kind of endless program.

#![allow(
    clippy::unwrap_used,
    reason = "clippy.toml allows this in test functions, but not in their helpers"
)]

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use kringel::{Engine, RunError};

const PROGRAMS: &[&str] = &[
    "while True: pass",
    "while 1:\n    x = [1, 2]\n    if x:\n        continue",
    "def f():\n    while True: g()\ndef g(): pass\nf()",
    "for x in range(10**30): pass",
    "x = [1]\nfor y in x: x.append(y)",
    "class A:\n    def __iter__(self): return self\n    def __next__(self): return 1\nfor x in A(): pass",
    "class A:\n    def __getitem__(self, index): return 1\nfor x in A(): pass",
    "class A:\n    def __iter__(self): return self\n    def __next__(self): return 1\n[x for x in A()]",
    "class A:\n    def __iter__(self): return self\n    def __next__(self): return 1\nlist(A())",
    "class A:\n    def __iter__(self): return self\n    def __next__(self): return 1\nprint(*A())",
    "class A:\n    def __iter__(self): return self\n    def __next__(self): return 1\na, *b = A()",
    "class A:\n    def __iter__(self): return self\n    def __next__(self): return 1\n5 in A()",
    "5.5 in range(10**30)",
    "class A:\n    def __init__(self):\n        while True: pass\nA()",
    "class A:\n    while True: pass",
    "class A:\n    def __eq__(self, other):\n        while True: pass\n[A()] == [A()]",
    "class A:\n    def __getattr__(self, name):\n        while True: pass\nA().x",
    "class A:\n    @property\n    def x(self):\n        while True: pass\nA().x",
    "class A:\n    x = property(None, lambda self, value: [0 for i in range(10**30)])\nA().x = 1",
    // Finding the name of the called object for a message must not replace the request.
    "class A:\n    def __str__(self): return self.missing\nclass B:\n    def __iter__(self):\n        while True: pass\nA()(*B())",
    "class S(str):\n    def __eq__(self, other):\n        while True: pass\n    def __hash__(self): return 1\ndef f(a): pass\nf(**{S('a'): 1})",
];

/// Afterwards, the same engine runs another program as if nothing had happened.
#[test]
fn a_request_stops_every_kind_of_loop() {
    let after = kringel::compile(
        "class B:\n    def __init__(self): self.x = [1]\nB().x[0]",
        "b.py",
    );
    let after = after.unwrap();
    thread::scope(|scope| {
        for source in PROGRAMS {
            let after = &after;
            scope.spawn(move || {
                let program = kringel::compile(source, "app.py").unwrap();
                let mut engine = Engine::builder().build();
                let handle = engine.stop_handle();
                let (is_over, over) = mpsc::channel::<()>();
                let stopper = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(30));
                    handle.stop();
                    // Without this, a loop that ignores the request would run forever.
                    let waited = over.recv_timeout(Duration::from_secs(10));
                    if waited == Err(RecvTimeoutError::Timeout) {
                        eprintln!("this program does not stop:\n{source}");
                        std::process::abort();
                    }
                });
                assert_eq!(engine.run(&program), Err(RunError::Stopped), "{source}");
                is_over.send(()).unwrap();
                stopper.join().unwrap();
                assert_eq!(engine.run(after), Ok(()), "{source}");
            });
        }
    });
}
