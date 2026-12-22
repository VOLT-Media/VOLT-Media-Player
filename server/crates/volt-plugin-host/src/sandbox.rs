//! Runs a plugin's WebAssembly. It has its own memory and nothing else: no files, no network,
//! no clock. Whatever it needs it asks VOLT for, through one function that VOLT answers.
//!
//! The plugin exports `memory`, `volt_alloc(length) -> pointer` and
//! `volt_call(pointer, length) -> pointer << 32 | length`. VOLT offers `volt.host_call` with
//! the shape of `volt_call`. Everything that passes is JSON.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use wasmi::{Caller, Config, Engine, Extern, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder};

const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// About a few seconds of work on a slow computer.
const FUEL: u64 = 1_000_000_000;

/// Answers what a plugin asks for. The error is a sentence the plugin can show.
pub trait HostCalls {
    fn call(&mut self, method: &str, input: Value) -> std::result::Result<Value, String>;
}

/// A plugin's code, checked and ready to run.
#[derive(Clone)]
pub struct Program {
    engine: Engine,
    module: Module,
}

impl std::fmt::Debug for Program {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Program").finish_non_exhaustive()
    }
}

struct State<'a> {
    host: &'a mut dyn HostCalls,
    limits: StoreLimits,
}

impl Program {
    pub fn load(code: &[u8]) -> Result<Self> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, code)
            .map_err(|error| anyhow!("This plugin’s code can’t be read: {error}"))?;
        if let Some(import) = module.imports().find(|import| (import.module(), import.name()) != ("volt", "host_call")) {
            bail!("This plugin needs something VOLT doesn’t have: {}.{}.", import.module(), import.name());
        }
        for export in ["memory", "volt_alloc", "volt_call"] {
            if module.get_export(export).is_none() {
                bail!("This plugin’s code is incomplete: {export} is missing.");
            }
        }
        Ok(Self { engine, module })
    }

    /// Runs the plugin once, from a clean start. A failure inside the plugin is an error here;
    /// what the plugin itself refuses comes back as `Ok(Err(sentence))`.
    pub fn run(&self, input: &Value, host: &mut dyn HostCalls) -> Result<std::result::Result<Value, String>> {
        self.run_within(FUEL, input, host)
    }

    fn run_within(
        &self,
        fuel: u64,
        input: &Value,
        host: &mut dyn HostCalls,
    ) -> Result<std::result::Result<Value, String>> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .memories(1)
            .table_elements(100_000)
            .build();
        let mut store = Store::new(&self.engine, State { host, limits });
        store.limiter(|state| &mut state.limits);
        store.set_fuel(fuel)?;
        let mut linker = <Linker<State<'_>>>::new(&self.engine);
        linker.func_wrap("volt", "host_call", host_call)?;
        let instance = linker.instantiate_and_start(&mut store, &self.module)?;
        let memory = instance.get_memory(&store, "memory").context("the plugin has no memory")?;
        let alloc = instance.get_typed_func::<i32, i32>(&store, "volt_alloc")?;
        let call = instance.get_typed_func::<(i32, i32), i64>(&store, "volt_call")?;

        let input = serde_json::to_vec(input)?;
        let length = i32::try_from(input.len())?;
        let start = alloc.call(&mut store, length)?;
        memory
            .write(&mut store, address(start), &input)
            .map_err(|_| anyhow!("the plugin gave VOLT a wrong address"))?;
        let answer = call.call(&mut store, (start, length))?;
        opened(read(memory.data(&store), answer)?)
    }
}

/// Pointers are unsigned, but WebAssembly passes them as signed numbers.
fn address(pointer: i32) -> usize {
    pointer.cast_unsigned() as usize
}

fn read(memory: &[u8], place: i64) -> Result<Value> {
    let place = place.cast_unsigned();
    let start = usize::try_from(place >> 32)?;
    let length = usize::try_from(place & 0xffff_ffff)?;
    if length > MAX_MESSAGE_BYTES {
        bail!("the plugin’s message is too large");
    }
    let bytes = start
        .checked_add(length)
        .and_then(|end| memory.get(start..end))
        .context("the plugin gave VOLT a wrong address")?;
    serde_json::from_slice(bytes).context("the plugin’s message can’t be read")
}

fn opened(mut answer: Value) -> Result<std::result::Result<Value, String>> {
    if let Some(error) = answer["error"].as_str() {
        return Ok(Err(error.to_string()));
    }
    match answer.get_mut("ok") {
        Some(value) => Ok(Ok(value.take())),
        None => bail!("the plugin answered with neither ok nor error"),
    }
}

fn host_call(mut caller: Caller<'_, State<'_>>, start: i32, length: i32) -> std::result::Result<i64, wasmi::Error> {
    answer_call(&mut caller, start, length).map_err(|error| wasmi::Error::new(format!("{error:#}")))
}

fn memory_of(caller: &Caller<'_, State<'_>>) -> Result<Memory> {
    caller.get_export("memory").and_then(Extern::into_memory).context("the plugin has no memory")
}

fn answer_call(caller: &mut Caller<'_, State<'_>>, start: i32, length: i32) -> Result<i64> {
    let memory = memory_of(caller)?;
    let place = (i64::from(start) << 32) | i64::from(length.cast_unsigned());
    let mut asked = read(memory.data(&*caller), place)?;
    let method = asked["method"].as_str().context("the plugin didn’t say what it wants")?.to_string();
    let answer = match caller.data_mut().host.call(&method, asked["input"].take()) {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": error }),
    };
    let answer = serde_json::to_vec(&answer)?;
    let length = i32::try_from(answer.len())?;
    let alloc = caller
        .get_export("volt_alloc")
        .and_then(Extern::into_func)
        .context("the plugin has no volt_alloc")?
        .typed::<i32, i32>(&*caller)?;
    let start = alloc.call(&mut *caller, length)?;
    memory
        .write(&mut *caller, address(start), &answer)
        .map_err(|_| anyhow!("the plugin gave VOLT a wrong address"))?;
    Ok((i64::from(start) << 32) | i64::from(length))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo(Vec<String>);

    impl HostCalls for Echo {
        fn call(&mut self, method: &str, input: Value) -> std::result::Result<Value, String> {
            self.0.push(method.to_string());
            if method == "no" { Err("Not that.".into()) } else { Ok(input) }
        }
    }

    /// A plugin that passes its own input on to VOLT and answers with what VOLT said.
    const RELAY: &str = r#"(module
        (import "volt" "host_call" (func $host (param i32 i32) (result i64)))
        (memory (export "memory") 1)
        (global $next (mut i32) (i32.const 1024))
        (func (export "volt_alloc") (param i32) (result i32)
            (global.get $next)
            (global.set $next (i32.add (global.get $next) (local.get 0))))
        (func (export "volt_call") (param i32 i32) (result i64)
            (call $host (local.get 0) (local.get 1))))"#;

    fn program(text: &str) -> Program {
        Program::load(&wat::parse_str(text).unwrap()).unwrap()
    }

    fn with_body(body: &str) -> Program {
        program(&format!(
            r#"(module (memory (export "memory") 1)
                (func (export "volt_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "volt_call") (param i32 i32) (result i64) {body}))"#
        ))
    }

    #[test]
    fn a_plugin_talks_to_volt_and_starts_clean_every_time() {
        let relay = program(RELAY);
        let mut host = Echo(Vec::new());
        for number in 0..3 {
            let answer = relay.run(&json!({ "method": "yes", "input": { "n": number, "text": "Wünsche" } }), &mut host);
            assert_eq!(answer.unwrap(), Ok(json!({ "n": number, "text": "Wünsche" })));
        }
        assert_eq!(relay.run(&json!({ "method": "no" }), &mut host).unwrap(), Err("Not that.".to_string()));
        assert_eq!(host.0, ["yes", "yes", "yes", "no"]);
    }

    #[test]
    fn a_broken_plugin_cannot_take_volt_down() {
        let mut host = Echo(Vec::new());
        for body in [
            "(loop (br 0)) (i64.const 0)",
            "(unreachable)",
            // Far outside its memory.
            "(i64.const 0x7fffffff00000010)",
            "(i64.const 0x00000000ffffffff)",
            // Not JSON.
            "(i64.const 0x0000100000000004)",
        ] {
            assert!(with_body(body).run_within(1_000_000, &json!({}), &mut host).is_err(), "{body}");
        }
        // Asking for more memory than allowed fails, and the plugin carries on without it.
        let greedy = with_body("(i32.const 0) (memory.grow (i32.const 5000)) (i32.const 1) i32.add i32.store8 (i64.const 1)");
        assert!(greedy.run(&json!({}), &mut host).is_err());
    }

    #[test]
    fn only_volts_own_function_can_be_used() {
        let load = |text: &str| Program::load(&wat::parse_str(text).unwrap()).unwrap_err().to_string();
        assert!(load(r#"(module (import "wasi_snapshot_preview1" "fd_write" (func (param i32))))"#).contains("fd_write"));
        assert!(load("(module)").contains("memory is missing"));
        assert!(Program::load(b"not code").is_err());
    }
}
