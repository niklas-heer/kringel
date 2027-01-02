use kringel::{CallbackError, Context, Engine, Module, VerifiedProgram};

pub fn engine(
    prefix: String,
    program: &VerifiedProgram,
) -> Result<Engine, Box<dyn std::error::Error>> {
    let mut tools = Module::new("tools");
    tools.try_function(
        "shout",
        &["name"],
        move |_: &mut Context<'_>, name: String| {
            if name.is_empty() {
                return Err(CallbackError::value_error("empty"));
            }
            Ok(format!("{prefix}{}", name.to_uppercase()))
        },
    )?;
    let mut engine = Engine::builder().module(tools).build()?;
    engine.run(program)?;
    Ok(engine)
}
