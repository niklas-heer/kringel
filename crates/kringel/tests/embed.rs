//! Exercise the embedding example with a single program shared by both engines.

#![cfg(feature = "compiler")]

#[path = "../examples/embed/tools.rs"]
mod example;

#[test]
fn the_example_preserves_state_and_tracebacks() {
    let code = kringel::compile(include_str!("../examples/embed/greet.py"), "greet.py").unwrap();
    let mut first = example::engine("A: ".into(), &code).unwrap();
    let mut second = example::engine("B: ".into(), &code).unwrap();
    let reply: (u64, String) = first.call("greet", ("Ada",)).unwrap();
    assert_eq!(reply, (1, "A: ADA".into()));
    let greet = first.get("greet").unwrap();
    first.collect().unwrap();
    assert_eq!(
        first.call_handle::<(u64, String)>(&greet, ("",)).unwrap(),
        (2, "empty".into())
    );
    assert_eq!(
        first
            .call_handle::<(u64, String)>(&greet, ("Ada",))
            .unwrap(),
        (3, "A: ADA".into())
    );
    assert!(matches!(
        second.call_handle::<()>(&greet, ("Ada",)),
        Err(kringel::HostError::InvalidHandle)
    ));
    std::thread::spawn(move || {
        assert_eq!(
            second.call::<(u64, String)>("greet", ("Ada",)).unwrap(),
            (1, "B: ADA".into())
        );
        second.close().unwrap();
    })
    .join()
    .unwrap();
    let Err(kringel::HostError::Run(kringel::RunError::Python(error))) =
        first.call::<()>("fail", ())
    else {
        panic!("expected LookupError")
    };
    assert_eq!(error.kind, Some(kringel::ErrorKind::LookupError));
    assert_eq!(error.message, "missing");
    assert_eq!(error.traceback.last().unwrap().file, "greet.py");
    assert_eq!(error.traceback.last().unwrap().line, 13);
    assert_eq!(
        first.call::<(u64, String)>("greet", ("Ada",)).unwrap(),
        (4, "A: ADA".into())
    );
    first.close().unwrap();
}
